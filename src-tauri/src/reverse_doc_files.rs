//! Byte snapshots and exact-path recovery for documents in the selected worktree.

use crate::git_commands::git_output;
use crate::reverse_doc_model::{relative_path, workspace_target};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use similar::TextDiff;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
#[cfg(windows)]
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const TEXT_LIMIT: u64 = 4 * 1024 * 1024;
const DIFF_LIMIT: usize = 256 * 1024;
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

#[path = "reverse_doc_portal.rs"]
mod portal;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct PortalReceipt {
    fingerprint: Fingerprint,
    source: String,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    repo: PathBuf,
    doc_dir: String,
    storage: PathBuf,
    files: BTreeMap<String, Fingerprint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    portal: Option<PortalReceipt>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Fingerprint {
    sha256: String,
    size: u64,
}

impl Fingerprint {
    fn bytes(bytes: &[u8]) -> Self {
        Self {
            sha256: format!("{:x}", Sha256::digest(bytes)),
            size: bytes.len() as u64,
        }
    }
}

fn error(action: &str, path: &Path, error: io::Error) -> String {
    format!("{action} {}：{error}", path.display())
}

pub(crate) fn linked(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn metadata(path: &Path) -> Result<Option<Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(error("无法检查路径", path, e)),
    }
}

fn document_root(repo: &str, doc_dir: &str) -> Result<(PathBuf, PathBuf), String> {
    let repo = Path::new(repo);
    let root = repo
        .canonicalize()
        .map_err(|e| error("无法访问文档仓", repo, e))?;
    if !root.is_dir() {
        return Err("文档仓必须是一个目录".into());
    }
    let docs = workspace_target(&root, doc_dir)?;
    if metadata(&docs)?.is_some_and(|entry| !entry.is_dir() || linked(&entry)) {
        return Err("文档目录必须是普通目录".into());
    }
    Ok((root, docs))
}

pub(super) fn within_docs(doc_dir: &str, path: &str) -> bool {
    relative_path(path)
        && path
            .strip_prefix(doc_dir)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn doc_file(root: &Path, doc_dir: &str, file: &str) -> Result<PathBuf, String> {
    if !within_docs(doc_dir, file) {
        return Err(format!("文件不在文档目录下：{file}"));
    }
    workspace_target(root, file)
}

fn open_file(path: &Path) -> Result<Option<File>, String> {
    if let Some(metadata) = metadata(path)? {
        if !metadata.is_file() || linked(&metadata) {
            return Err(format!("文档路径不是普通文件：{}", path.display()));
        }
    } else {
        return Ok(None);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Inspect the entry itself if it becomes a reparse point between check and open.
        options.custom_flags(0x0020_0000);
    }
    let file = options
        .open(path)
        .map_err(|e| error("无法读取文件", path, e))?;
    let metadata = file
        .metadata()
        .map_err(|e| error("无法检查已打开的文件", path, e))?;
    if !metadata.is_file() || linked(&metadata) {
        return Err(format!("文档路径不是普通文件：{}", path.display()));
    }
    Ok(Some(file))
}

fn fingerprint(path: &Path, mut copy: Option<&mut File>) -> Result<Option<Fingerprint>, String> {
    let Some(mut file) = open_file(path)? else {
        return Ok(None);
    };
    let before = file
        .metadata()
        .map_err(|e| error("无法检查文件", path, e))?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut size = 0_u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| error("无法读取文件", path, e))?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
        size += read as u64;
        if let Some(copy) = copy.as_mut() {
            copy.write_all(&buffer[..read])
                .map_err(|e| error("无法备份文档", path, e))?;
        }
    }
    let after = file
        .metadata()
        .map_err(|e| error("无法检查文件", path, e))?;
    if size != before.len()
        || size != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err(format!(
            "正在读取的文件发生了改动，请保存后重试：{}",
            path.display()
        ));
    }
    Ok(Some(Fingerprint {
        sha256: format!("{:x}", hash.finalize()),
        size,
    }))
}

fn bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let Some(file) = open_file(path)? else {
        return Ok(None);
    };
    let mut buf = Vec::new();
    file.take(TEXT_LIMIT + 1)
        .read_to_end(&mut buf)
        .map_err(|e| error("无法读取文档内容", path, e))?;
    if buf.len() as u64 > TEXT_LIMIT {
        return Err(format!(
            "文件超过文档差异或恢复上限（4 MiB）：{}",
            path.display()
        ));
    }
    Ok(Some(buf))
}

struct Temporary(PathBuf);

impl Temporary {
    fn create(parent: &Path) -> Result<(Self, File), String> {
        loop {
            let name = format!(
                ".ai-workbench-doc-{}-{}.tmp",
                std::process::id(),
                NEXT_ID.fetch_add(1, Ordering::Relaxed)
            );
            let path = parent.join(name);
            match OpenOptions::new().create_new(true).write(true).open(&path) {
                Ok(file) => return Ok((Self(path), file)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(error("无法创建临时文件", &path, e)),
            }
        }
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn outside_storage(root: &Path, storage: &Path) -> Result<PathBuf, String> {
    if !storage.is_absolute()
        || storage
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("文档备份目录须为本机应用数据中的绝对路径".into());
    }
    let mut prefix = storage;
    loop {
        if let Some(meta) = metadata(prefix)? {
            if !meta.is_dir() || linked(&meta) {
                return Err(format!("文档备份目录不可用：{}", prefix.display()));
            }
            break;
        }
        prefix = prefix.parent().ok_or("无法访问文档备份目录")?;
    }
    let canonical = prefix
        .canonicalize()
        .map_err(|e| error("无法定位文档备份目录", prefix, e))?;
    let absolute = canonical.join(
        storage
            .strip_prefix(prefix)
            .map_err(|_| "文档备份路径无效")?,
    );
    if absolute.starts_with(root) {
        return Err("文档备份目录必须位于文档仓之外".into());
    }
    Ok(absolute)
}

fn ensure_storage_dir(path: &Path) -> Result<(), String> {
    if let Some(meta) = metadata(path)? {
        if !meta.is_dir() || linked(&meta) {
            return Err(format!("文档备份目录不可用：{}", path.display()));
        }
        return Ok(());
    }
    fs::create_dir_all(path).map_err(|e| error("无法创建文档备份目录", path, e))
}

fn blob_path(storage: &Path, sha256: &str) -> Result<PathBuf, String> {
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("文档备份摘要无效".into());
    }
    let blobs = storage.join("blobs");
    if !metadata(&blobs)?.is_some_and(|entry| entry.is_dir() && !linked(&entry)) {
        return Err("文档备份数据目录缺失".into());
    }
    Ok(blobs.join(sha256))
}

fn capture_file(path: &Path, storage: &Path) -> Result<Option<Fingerprint>, String> {
    let Some(item) = fingerprint(path, None)? else {
        return Ok(None);
    };
    let blob = blob_path(storage, &item.sha256)?;
    if let Some(existing) = metadata(&blob)? {
        if !existing.is_file() || linked(&existing) || existing.len() != item.size {
            return Err("存在不完整的文档备份".into());
        }
        return Ok(Some(item));
    }
    let (temporary, mut copy) = Temporary::create(&storage.join("blobs"))?;
    if fingerprint(path, Some(&mut copy))?.as_ref() != Some(&item) {
        return Err(format!(
            "备份期间文件发生改动，请保存后重试：{}",
            path.display()
        ));
    }
    copy.sync_all()
        .map_err(|e| error("无法保存文档备份", &blob, e))?;
    drop(copy);
    fs::rename(&temporary.0, &blob).map_err(|e| error("无法保存文档备份", &blob, e))?;
    Ok(Some(item))
}

fn relative_document_path(root: &Path, path: &Path) -> Result<String, String> {
    path.strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .map(|path| path.replace(std::path::MAIN_SEPARATOR, "/"))
        .ok_or_else(|| "文档路径不是有效的 UTF-8".into())
}

fn scan(
    root: &Path,
    docs: PathBuf,
    storage: Option<&Path>,
) -> Result<BTreeMap<String, Fingerprint>, String> {
    let mut files = BTreeMap::new();
    let Some(meta) = metadata(&docs)? else {
        return Ok(files);
    };
    if !meta.is_dir() || linked(&meta) {
        return Err("文档目录必须是普通目录".into());
    }
    let mut dirs = vec![docs];
    while let Some(dir) = dirs.pop() {
        workspace_target(root, &relative_document_path(root, &dir)?)?;
        if !metadata(&dir)?.is_some_and(|meta| meta.is_dir() && !linked(&meta)) {
            return Err(format!("扫描期间文档目录发生变化：{}", dir.display()));
        }
        let entries = fs::read_dir(&dir).map_err(|e| error("无法读取文档目录", &dir, e))?;
        for entry in entries {
            let entry = entry.map_err(|e| error("无法读取目录项", &dir, e))?;
            let path = entry.path();
            let Some(meta) = metadata(&path)? else {
                return Err("扫描期间文档发生变化，请保存后重试".into());
            };
            if linked(&meta) || entry.file_name().eq_ignore_ascii_case(".git") {
                continue;
            }
            if meta.is_dir() {
                dirs.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let relative = relative_document_path(root, &path)?;
            workspace_target(root, &relative)?;
            let value = match storage {
                Some(storage) => capture_file(&path, storage)?,
                None => fingerprint(&path, None)?,
            }
            .ok_or("扫描期间文档发生变化，请保存后重试")?;
            files.insert(relative, value);
        }
    }
    Ok(files)
}

pub(crate) fn snapshot(repo: &str, doc_dir: &str, storage: &Path) -> Result<Snapshot, String> {
    let (root, docs) = document_root(repo, doc_dir)?;
    let storage = outside_storage(&root, storage)?;
    ensure_storage_dir(&storage)?;
    ensure_storage_dir(&storage.join("blobs"))?;
    let files = scan(&root, docs, Some(&storage))?;
    let snapshot = Snapshot {
        repo: root,
        doc_dir: doc_dir.to_owned(),
        storage,
        files,
        portal: None,
    };
    let manifest = serde_json::to_vec(&snapshot).map_err(|e| e.to_string())?;
    let name = format!("snapshot-{}.json", Fingerprint::bytes(&manifest).sha256);
    let (temporary, mut file) = Temporary::create(&snapshot.storage)?;
    file.write_all(&manifest)
        .and_then(|_| file.sync_all())
        .map_err(|e| error("无法保存文档快照清单", &temporary.0, e))?;
    drop(file);
    let path = snapshot.storage.join(name);
    fs::rename(&temporary.0, &path).map_err(|e| error("无法发布文档快照清单", &path, e))?;
    Ok(snapshot)
}

fn same_location(snapshot: &Snapshot, root: &Path, doc_dir: &str) -> Result<(), String> {
    if snapshot.repo != root || snapshot.doc_dir != doc_dir {
        return Err("文档快照与当前文档目录不一致".into());
    }
    Ok(())
}

fn changes(
    before: &BTreeMap<String, Fingerprint>,
    after: &BTreeMap<String, Fingerprint>,
) -> Vec<String> {
    before
        .keys()
        .chain(after.keys())
        .filter(|key| before.get(*key) != after.get(*key))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub(crate) fn changed(repo: &str, doc_dir: &str, before: &Snapshot) -> Result<Vec<String>, String> {
    let (root, docs) = document_root(repo, doc_dir)?;
    same_location(before, &root, doc_dir)?;
    Ok(changes(&before.files, &scan(&root, docs, None)?))
}

pub(crate) fn snapshot_changes(before: &Snapshot, after: &Snapshot) -> Result<Vec<String>, String> {
    same_location(before, &after.repo, &after.doc_dir)?;
    Ok(changes(&before.files, &after.files))
}

/// Files created by a generation run and later deleted from the document directory.
pub(crate) fn missing_created_files(
    repo: &str,
    doc_dir: &str,
    before: &Snapshot,
    latest: &Snapshot,
) -> Result<Vec<String>, String> {
    let (root, docs) = document_root(repo, doc_dir)?;
    same_location(before, &root, doc_dir)?;
    same_location(latest, &root, doc_dir)?;
    let current = scan(&root, docs, None)?;
    Ok(latest
        .files
        .keys()
        .filter(|path| !before.files.contains_key(*path) && !current.contains_key(*path))
        .cloned()
        .collect())
}

fn backup_path(snapshot: &Snapshot, file: &str) -> Result<Option<PathBuf>, String> {
    if !within_docs(&snapshot.doc_dir, file) {
        return Err(format!("文件不在文档快照目录下：{file}"));
    }
    let Some(value) = snapshot.files.get(file) else {
        return Ok(None);
    };
    let storage = outside_storage(&snapshot.repo, &snapshot.storage)?;
    if storage != snapshot.storage {
        return Err("文档备份目录已改变".into());
    }
    blob_path(&storage, &value.sha256).map(Some)
}

fn stored_bytes(snapshot: &Snapshot, file: &str) -> Result<Option<Vec<u8>>, String> {
    let Some(path) = backup_path(snapshot, file)? else {
        return Ok(None);
    };
    let content = bytes(&path)?.ok_or("缺少文档快照内容")?;
    if Some(&Fingerprint::bytes(&content)) != snapshot.files.get(file) {
        return Err("文档快照内容校验失败".into());
    }
    Ok(Some(content))
}

pub(super) struct Delivery {
    pub reviewed: Snapshot,
    pub paths: BTreeMap<String, Option<Vec<u8>>>,
    pub daily: Option<DailyReceipt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct DailyReceipt {
    pub path: String,
    fingerprint: Fingerprint,
}

impl Delivery {
    pub(super) fn verify(&self, repo: &str, doc_dir: &str) -> Result<(), String> {
        verify_unchanged(repo, doc_dir, &self.reviewed)
    }
}

fn verify_unchanged(repo: &str, doc_dir: &str, reviewed: &Snapshot) -> Result<(), String> {
    let changed = changed(repo, doc_dir, reviewed)?;
    if changed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "文档与本轮快照不一致，已暂停交付；请核对并恢复到本轮文档后重试：{}",
            changed.join("、")
        ))
    }
}

pub(super) fn freeze_delivery(
    repo: &str,
    doc_dir: &str,
    before: &Snapshot,
    reviewed: &Snapshot,
    daily: Option<(&str, &str, &str)>,
    previous: Option<&DailyReceipt>,
) -> Result<Delivery, String> {
    let changed = snapshot_changes(before, reviewed)?;
    verify_unchanged(repo, doc_dir, reviewed)?;
    reviewed.check_portal_source()?;
    let daily_path = daily.map(|(date, _, _)| format!("{doc_dir}/updates/{date}.md"));
    let mut paths = BTreeMap::new();
    for path in changed {
        if daily_path
            .as_ref()
            .is_some_and(|daily| path.eq_ignore_ascii_case(daily))
        {
            continue;
        }
        if !path.to_ascii_lowercase().ends_with(".md") && !reviewed.is_synced_portal(&path) {
            return Err(format!(
                "本轮交付仅包含 Markdown 和宿主同步的门户，请先处理其他文件改动：{path}"
            ));
        }
        paths.insert(path.clone(), stored_bytes(reviewed, &path)?);
    }
    let mut reviewed = reviewed.clone();
    let mut receipt = None;
    if let Some(((date, run_id, body), path)) = daily.zip(daily_path) {
        let approved = match previous {
            Some(previous) if previous.path == path => Some(&previous.fingerprint),
            _ => before.files.get(&path),
        };
        if reviewed.files.get(&path) != approved {
            return Err(format!("每日更新文件只能由宿主追加，已暂停交付：{path}"));
        }
        if !paths.is_empty() || previous.is_some() {
            let content = append_daily_checked(repo, doc_dir, date, run_id, body, Some(approved))?;
            let fingerprint = Fingerprint::bytes(&content);
            let disk_path = doc_file(&reviewed.repo, doc_dir, &path)?;
            if capture_file(&disk_path, &reviewed.storage)?.as_ref() != Some(&fingerprint) {
                return Err(format!("每日更新文件与本轮快照不一致，已暂停交付：{path}"));
            }
            reviewed.files.insert(path.clone(), fingerprint.clone());
            paths.insert(path.clone(), Some(content));
            receipt = Some(DailyReceipt { path, fingerprint });
        }
    }
    Ok(Delivery {
        reviewed,
        paths,
        daily: receipt,
    })
}

pub(super) struct DocumentState {
    pub changed: Vec<String>,
    pub markdown: HashSet<String>,
}

impl Snapshot {
    pub(super) fn is_synced_portal(&self, path: &str) -> bool {
        path == format!("{}/index.html", self.doc_dir)
            && self
                .portal
                .as_ref()
                .is_some_and(|receipt| self.files.get(path) == Some(&receipt.fingerprint))
    }

    pub(super) fn check_portal_source(&self) -> Result<(), String> {
        let Some(receipt) = &self.portal else {
            return Ok(());
        };
        let path = format!("{}/index.html", self.doc_dir);
        let portal = self.checkpoint_text(&path)?.ok_or("门户快照不存在")?.0;
        let markdown = self
            .tracked_markdown(&receipt.source)?
            .ok_or("门户来源日志已不存在")?
            .0;
        if !self.is_synced_portal(&path)
            || portal::render(&portal, &markdown, receipt.start, receipt.end)?.0 != portal
        {
            return Err("版本日志与门户不一致，请重新调用 document_sync_portal".into());
        }
        Ok(())
    }

    pub(super) fn sync_portal(
        &self,
        before: &Self,
        base: &str,
        source: &str,
        sha: &str,
        start: usize,
        end: usize,
    ) -> Result<(Self, String), String> {
        let path = format!("{}/index.html", self.doc_dir);
        let (markdown, revision) = self
            .tracked_markdown(source)?
            .ok_or("缺少 Markdown 版本日志")?;
        if revision != sha {
            return Err("版本日志指纹已变化，请重新读取".into());
        }
        let (original, _) = self
            .checkpoint_text(&path)?
            .ok_or("目录中没有可同步的 index.html 门户")?;
        if !self.is_synced_portal(&path) && self.files.get(&path) != before.files.get(&path) {
            return Err("门户有非宿主改动，暂停同步".into());
        }
        let repo = self.repo.to_str().ok_or("文档仓路径无效")?;
        let committed = read_checkpoint_file(repo, base, &path)?;
        if committed.is_none()
            || !equivalent_text(
                committed.as_deref(),
                stored_bytes(before, &path)?.as_deref(),
            )
        {
            return Err("初始门户不属于干净的 Git 基线，暂停同步".into());
        }
        let (html, version) = portal::render(&original, &markdown, start, end)?;
        let mut updated = if html == original {
            let live = doc_file(&self.repo, &self.doc_dir, &path)?;
            if fingerprint(&live, None)?.as_ref() != self.files.get(&path) {
                return Err("门户已被外部修改，暂停同步".into());
            }
            self.clone()
        } else {
            self.write_checkpoint(&path, &html, Some(&original))?
        };
        updated.portal = Some(PortalReceipt {
            fingerprint: updated.files[&path].clone(),
            source: source.into(),
            start,
            end,
        });
        Ok((updated, version))
    }

    pub(super) fn tracked_markdown(&self, path: &str) -> Result<Option<(String, String)>, String> {
        if !path.to_ascii_lowercase().ends_with(".md") || !within_docs(&self.doc_dir, path) {
            return Err("文档路径必须是文档目录内的相对 Markdown 路径".into());
        }
        self.checkpoint_text(path)
    }

    fn checkpoint_text(&self, path: &str) -> Result<Option<(String, String)>, String> {
        let Some(fingerprint) = self.files.get(path) else {
            return Ok(None);
        };
        let bytes = stored_bytes(self, path)?.ok_or("缺少文档快照内容")?;
        let text = String::from_utf8(bytes).map_err(|_| format!("文档不是有效的 UTF-8：{path}"))?;
        Ok(Some((text, fingerprint.sha256.clone())))
    }

    pub(super) fn tracked_write(
        &self,
        relative: &str,
        content: &str,
        expected_text: Option<&str>,
    ) -> Result<Self, String> {
        if !relative.to_ascii_lowercase().ends_with(".md") || content.contains('\0') {
            return Err("只能写入普通 Markdown 文档".into());
        }
        self.write_checkpoint(relative, content, expected_text)
    }

    fn write_checkpoint(
        &self,
        relative: &str,
        content: &str,
        expected_text: Option<&str>,
    ) -> Result<Self, String> {
        let repo = self.repo.to_str().ok_or("文档路径无效")?;
        let (root, _) = document_root(repo, &self.doc_dir)?;
        same_location(self, &root, &self.doc_dir)?;
        doc_file(&root, &self.doc_dir, relative)?;
        let expected = expected_text.map(|text| Fingerprint::bytes(text.as_bytes()));
        if self.files.get(relative) != expected.as_ref() {
            return Err(format!("文件已存在或原文与本轮快照不符：{relative}"));
        }
        let bytes = content.as_bytes();
        if bytes.len() as u64 > TEXT_LIMIT {
            return Err(format!("文档超过 4 MiB：{relative}"));
        }
        let fingerprint = Fingerprint::bytes(bytes);
        let storage = outside_storage(&root, &self.storage)?;
        if storage != self.storage {
            return Err("文档备份目录已改变".into());
        }
        let blob = blob_path(&storage, &fingerprint.sha256)?;
        if self::bytes(&blob)?.as_deref() != Some(bytes) {
            let (temporary, mut copy) = Temporary::create(&storage.join("blobs"))?;
            copy.write_all(bytes)
                .and_then(|_| copy.sync_all())
                .map_err(|error| self::error("无法保存文档备份", &blob, error))?;
            drop(copy);
            fs::rename(&temporary.0, &blob)
                .map_err(|error| self::error("无法发布文档备份", &blob, error))?;
        }
        apply_tracked_write(&root, &self.doc_dir, relative, expected.as_ref(), bytes)?;
        let mut updated = self.clone();
        updated.files.insert(relative.to_owned(), fingerprint);
        Ok(updated)
    }

    fn state(&self, current: &BTreeMap<String, Fingerprint>) -> DocumentState {
        DocumentState {
            changed: changes(&self.files, current),
            markdown: current
                .iter()
                .filter(|(path, file)| file.size > 0 && path.to_ascii_lowercase().ends_with(".md"))
                .map(|(path, _)| path.clone())
                .collect(),
        }
    }

    pub(super) fn snapshot_state(&self, after: &Self) -> DocumentState {
        self.state(&after.files)
    }

    pub(super) fn snapshot_markdown(&self, path: &str) -> Result<String, String> {
        markdown(path, stored_bytes(self, path)?)
    }

    pub(super) fn live_markdown(&self, path: &str) -> Result<String, String> {
        let (root, _) = document_root(self.repo.to_str().ok_or("文档路径无效")?, &self.doc_dir)?;
        same_location(self, &root, &self.doc_dir)?;
        markdown(path, bytes(&doc_file(&root, &self.doc_dir, path)?)?)
    }

    /// Live self-check reads the working tree without publishing a checkpoint.
    pub(super) fn live_citations(&self, summary: &mut String) -> Result<DocumentState, String> {
        let (root, docs) = document_root(self.repo.to_str().ok_or("文档路径无效")?, &self.doc_dir)?;
        same_location(self, &root, &self.doc_dir)?;
        let current = scan(&root, docs, None)?;
        let state = self.state(&current);
        for file in &state.changed {
            if !current.contains_key(file) {
                continue;
            }
            let path = doc_file(&root, &self.doc_dir, file)?;
            if current[file].size <= TEXT_LIMIT {
                if let Some(content) = bytes(&path)? {
                    append_reference_lines(&content, summary);
                }
            }
        }
        Ok(state)
    }

    pub(crate) fn append_citations(&self, changed: &[String], summary: &mut String) {
        for file in changed {
            if let Ok(Some(bytes)) = stored_bytes(self, file) {
                append_reference_lines(&bytes, summary);
            }
        }
    }
}

fn markdown(path: &str, content: Option<Vec<u8>>) -> Result<String, String> {
    if !path.to_ascii_lowercase().ends_with(".md") {
        return Err("请选择 Markdown 文档".into());
    }
    let content = content.ok_or("Markdown 文档不存在")?;
    if content.contains(&0) {
        return Err("Markdown 文档包含二进制内容".into());
    }
    String::from_utf8(content).map_err(|_| "Markdown 文档必须为 UTF-8 文本".into())
}

fn append_reference_lines(bytes: &[u8], summary: &mut String) {
    for line in String::from_utf8_lossy(bytes).lines() {
        if line.contains(":L") && line.contains('@') {
            summary.push('\n');
            summary.push_str(line);
        }
    }
}

fn unified(path: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> String {
    if old == new {
        return String::new();
    }
    let old_path = old.map_or_else(|| "/dev/null".to_owned(), |_| format!("a/{path}"));
    let new_path = new.map_or_else(|| "/dev/null".to_owned(), |_| format!("b/{path}"));
    let decode = |content: &[u8]| !content.contains(&0);
    let old_text = old.map_or(Some(""), |bytes| {
        decode(bytes)
            .then(|| std::str::from_utf8(bytes).ok())
            .flatten()
    });
    let new_text = new.map_or(Some(""), |bytes| {
        decode(bytes)
            .then(|| std::str::from_utf8(bytes).ok())
            .flatten()
    });
    let (Some(old_text), Some(new_text)) = (old_text, new_text) else {
        return format!("Binary files {old_path} and {new_path} differ\n");
    };
    let diff = TextDiff::configure()
        .timeout(Duration::from_secs(2))
        .diff_lines(old_text, new_text);
    let mut patch = diff.unified_diff().header(&old_path, &new_path).to_string();
    if patch.is_empty() {
        patch = format!("--- {old_path}\n+++ {new_path}\n");
    }
    if patch.len() > DIFF_LIMIT {
        patch.truncate(patch.floor_char_boundary(DIFF_LIMIT));
        patch.push_str("\n（其余差异超出显示上限）\n");
    }
    patch
}

pub(crate) fn diff(
    repo: &str,
    doc_dir: &str,
    before: &Snapshot,
    path: &str,
) -> Result<String, String> {
    let (root, _) = document_root(repo, doc_dir)?;
    same_location(before, &root, doc_dir)?;
    let current = bytes(&doc_file(&root, doc_dir, path)?)?;
    let original = stored_bytes(before, path)?;
    Ok(unified(path, original.as_deref(), current.as_deref()))
}

pub(crate) fn snapshot_diff(
    before: &Snapshot,
    after: &Snapshot,
    path: &str,
) -> Result<String, String> {
    same_location(before, &after.repo, &after.doc_dir)?;
    let original = stored_bytes(before, path)?;
    let current = stored_bytes(after, path)?;
    Ok(unified(path, original.as_deref(), current.as_deref()))
}

fn valid_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn read_checkpoint_file(
    repo: &str,
    sha: &str,
    path: &str,
) -> Result<Option<Vec<u8>>, String> {
    if !valid_sha(sha) || !relative_path(path) {
        return Err("旧文档缺少有效的提交版本或文件路径".into());
    }
    let listing = git_output(
        repo,
        &[
            "--no-replace-objects",
            "--literal-pathspecs",
            "ls-tree",
            "--full-tree",
            "-z",
            sha,
            "--",
            path,
        ],
    )?;
    if !listing.status.success() {
        return Err(format!("无法读取旧文档的提交版本：{sha}"));
    }
    for entry in listing.stdout.split(|b| *b == 0) {
        let Some(tab) = entry.iter().position(|b| *b == b'\t') else {
            continue;
        };
        if &entry[tab + 1..] != path.as_bytes() {
            continue;
        }
        let text = std::str::from_utf8(&entry[..tab]).map_err(|_| "旧文档的 Git 条目无效")?;
        let mut fields = text.split_ascii_whitespace();
        let mode = fields.next();
        let kind = fields.next();
        let hash = fields.next().ok_or("旧文档缺少版本摘要")?;
        if !matches!(mode, Some("100644" | "100755")) || kind != Some("blob") {
            return Err(format!("旧文档的提交版本不是普通文件：{path}"));
        }
        let size = git_output(repo, &["--no-replace-objects", "cat-file", "-s", hash])?;
        if !size.status.success()
            || std::str::from_utf8(&size.stdout)
                .ok()
                .and_then(|n| n.trim().parse::<u64>().ok())
                .is_none_or(|n| n > TEXT_LIMIT)
        {
            return Err(format!(
                "无法读取旧文档大小，或文档超过恢复上限（4 MiB）：{path}"
            ));
        }
        let content = git_output(repo, &["--no-replace-objects", "cat-file", "blob", hash])?;
        if !content.status.success() || content.stdout.len() as u64 > TEXT_LIMIT {
            return Err(format!("无法读取旧文档版本：{path}"));
        }
        return Ok(Some(content.stdout));
    }
    Ok(None)
}

fn equivalent_text(old: Option<&[u8]>, current: Option<&[u8]>) -> bool {
    if old == current {
        return true;
    }
    let (Some(old), Some(current)) = (old, current) else {
        return false;
    };
    let (Ok(old), Ok(current)) = (std::str::from_utf8(old), std::str::from_utf8(current)) else {
        return false;
    };
    old.replace("\r\n", "\n") == current.replace("\r\n", "\n")
}

struct WritePlan {
    relative: String,
    expected: Option<Fingerprint>,
    bytes: Option<Vec<u8>>,
}

fn publish_new_file(temporary: &Path, path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
        let wide =
            |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
        let from = wide(temporary);
        let to = wide(path);
        // Both buffers remain valid until MoveFileExW returns. With no replace
        // flag, the move fails if an editor created the destination meanwhile.
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|e| format!("无法恢复文档 {}：{e}", path.display()))
    }
    #[cfg(not(windows))]
    fs::hard_link(temporary, path).map_err(|e| error("无法恢复文档", path, e))
}

fn apply_write(root: &Path, doc_dir: &str, plan: WritePlan) -> Result<(), String> {
    let path = doc_file(root, doc_dir, &plan.relative)?;
    if fingerprint(&path, None)? != plan.expected {
        return Err(format!(
            "恢复期间文档发生改动，请核对后重试：{}",
            plan.relative
        ));
    }
    let Some(content) = plan.bytes else {
        return fs::remove_file(&path).map_err(|e| error("无法应用旧草稿记录的删除", &path, e));
    };
    let parent = path.parent().ok_or("文档缺少上级目录")?;
    fs::create_dir_all(parent).map_err(|e| error("无法创建文档目录", parent, e))?;
    let path = doc_file(root, doc_dir, &plan.relative)?;
    let (temporary, mut file) = Temporary::create(parent)?;
    file.write_all(&content)
        .and_then(|_| file.sync_all())
        .map_err(|e| error("无法准备恢复的文档", &path, e))?;
    drop(file);
    if fingerprint(&path, None)? != plan.expected {
        return Err(format!(
            "恢复期间文档发生改动，请核对后重试：{}",
            plan.relative
        ));
    }
    if plan.expected.is_some() {
        fs::rename(&temporary.0, &path).map_err(|e| error("无法恢复文档", &path, e))
    } else {
        publish_new_file(&temporary.0, &path)
    }
}

fn apply_tracked_write(
    root: &Path,
    doc_dir: &str,
    relative: &str,
    expected: Option<&Fingerprint>,
    content: &[u8],
) -> Result<(), String> {
    #[cfg(windows)]
    if let Some(expected) = expected {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let path = doc_file(root, doc_dir, relative)?;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(0x0020_0000)
            .open(&path)
            .map_err(|e| error("无法独占打开文档，请保存并关闭占用程序后重试", &path, e))?;
        let metadata = file
            .metadata()
            .map_err(|e| error("无法检查已打开的文档", &path, e))?;
        if !metadata.is_file()
            || linked(&metadata)
            || metadata.len() != expected.size
            || expected.size > TEXT_LIMIT
        {
            return Err(format!("文档已发生变化，暂停写入：{relative}"));
        }
        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut information) }
            .map_err(|error| format!("无法确认文档没有硬链接：{relative}：{error}"))?;
        if information.nNumberOfLinks != 1 {
            return Err(format!("不能覆盖有硬链接的文档：{relative}"));
        }
        let mut original = Vec::new();
        (&mut file)
            .take(TEXT_LIMIT + 1)
            .read_to_end(&mut original)
            .map_err(|e| error("无法读取当前文档", &path, e))?;
        if &Fingerprint::bytes(&original) != expected {
            return Err(format!("文档已发生变化，暂停写入：{relative}"));
        }
        let replace = |file: &mut File, bytes: &[u8]| -> io::Result<()> {
            file.seek(SeekFrom::Start(0))?;
            file.write_all(bytes)?;
            file.set_len(bytes.len() as u64)?;
            file.sync_all()
        };
        if let Err(write_error) = replace(&mut file, content) {
            replace(&mut file, &original)
                .map_err(|e| error("写入失败且无法恢复文档，请从备份核对", &path, e))?;
            return Err(error("无法写入文档", &path, write_error));
        }
        return Ok(());
    }
    apply_write(
        root,
        doc_dir,
        WritePlan {
            relative: relative.to_owned(),
            expected: expected.cloned(),
            bytes: Some(content.to_vec()),
        },
    )
}

#[cfg(test)]
fn append_daily(
    repo: &str,
    doc_dir: &str,
    date: &str,
    run_id: &str,
    body: &str,
) -> Result<(), String> {
    append_daily_checked(repo, doc_dir, date, run_id, body, None).map(|_| ())
}

fn append_daily_checked(
    repo: &str,
    doc_dir: &str,
    date: &str,
    run_id: &str,
    body: &str,
    reviewed: Option<Option<&Fingerprint>>,
) -> Result<Vec<u8>, String> {
    if date.len() != 10
        || chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .ok()
            .is_none_or(|value| value.format("%Y-%m-%d").to_string() != date)
    {
        return Err("每日更新日期须使用有效的 YYYY-MM-DD 格式".into());
    }
    if run_id.is_empty()
        || run_id.len() > 64
        || !run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("每日更新缺少有效的任务编号".into());
    }
    let (root, _) = document_root(repo, doc_dir)?;
    let relative = format!("{doc_dir}/updates/{date}.md");
    let path = doc_file(&root, doc_dir, &relative)?;
    let existing = bytes(&path)?;
    let expected = existing.as_deref().map(Fingerprint::bytes);
    if reviewed.is_some_and(|reviewed| reviewed != expected.as_ref()) {
        return Err(format!(
            "每日更新文件与本轮快照不一致，已暂停交付：{relative}"
        ));
    }
    let text = std::str::from_utf8(existing.as_deref().unwrap_or_default())
        .map_err(|_| format!("每日更新文件不是 UTF-8：{relative}"))?;
    if text.contains('\0') || body.contains('\0') {
        return Err(format!("每日更新包含无效文本：{relative}"));
    }
    let marker = format!("<!-- ai-workbench-reverse-doc:{run_id} -->");
    if text.lines().any(|line| line == marker) {
        return Ok(existing.unwrap_or_default());
    }

    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let body = body.trim();
    let body = if body.is_empty() {
        "- 本轮未生成摘要。"
    } else {
        body
    };
    if body.len() as u64 > TEXT_LIMIT {
        return Err(format!("每日更新超过 4 MiB：{relative}"));
    }
    let mut output = text.to_owned();
    if output.is_empty() {
        output.push_str(&format!("# {date} 功能更新{newline}{newline}"));
    } else {
        if !output.ends_with('\n') {
            output.push_str(newline);
        }
        output.push_str(newline);
    }
    output.push_str(&format!(
        "## 增量更新{newline}{newline}{marker}{newline}{newline}"
    ));
    for line in body.lines() {
        output.push_str(line);
        output.push_str(newline);
    }
    if output.len() as u64 > TEXT_LIMIT {
        return Err(format!("每日更新超过 4 MiB：{relative}"));
    }
    let content = output.into_bytes();
    apply_tracked_write(&root, doc_dir, &relative, expected.as_ref(), &content)?;
    Ok(content)
}

fn line_destination(line: &str, start: usize) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    if bytes.get(start) == Some(&b'<') {
        let close = line.get(start + 1..)?.find('>')? + start + 1;
        return Some((close + 1, close + 1));
    }
    let mut balance = 0;
    let mut cursor = start;
    while let Some(&byte) = bytes.get(cursor) {
        match byte {
            b'\\' => cursor += 1,
            b'(' => balance += 1,
            b')' if balance == 0 => {
                let raw = line.get(start..cursor)?.trim_end();
                // Link titles are optional and begin after whitespace.
                let title = [" \"", " '"]
                    .into_iter()
                    .filter_map(|prefix| raw.find(prefix))
                    .min()
                    .filter(|_| raw.ends_with(['\'', '"']));
                return Some((start + title.unwrap_or(raw.len()), cursor));
            }
            b')' => balance -= 1,
            _ => {}
        }
        cursor += 1;
    }
    None
}

fn resolve_link(source: &str, target: &str) -> Option<String> {
    if target.is_empty() || target.starts_with('/') || target.contains(':') {
        return None;
    }
    let mut components = source.split('/').collect::<Vec<_>>();
    components.pop()?;
    for component in target.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                components.pop()?;
            }
            _ => components.push(component),
        }
    }
    Some(components.join("/"))
}

fn relative_link(source: &str, target: &str) -> String {
    let mut directory = source.split('/').collect::<Vec<_>>();
    directory.pop();
    let destination = target.split('/').collect::<Vec<_>>();
    let common = directory
        .iter()
        .zip(&destination)
        .take_while(|(a, b)| a == b)
        .count();
    format!(
        "{}{}",
        "../".repeat(directory.len() - common),
        destination[common..].join("/")
    )
}

fn rewrite_destination(
    raw: &str,
    before: &str,
    after: &str,
    moves: &BTreeMap<String, String>,
) -> Option<String> {
    let angle = raw.starts_with('<');
    let raw = raw
        .strip_prefix('<')
        .and_then(|raw| raw.strip_suffix('>'))
        .unwrap_or(raw);
    let (target, suffix) = raw.split_at(raw.find(['?', '#']).unwrap_or(raw.len()));
    let decoded = decode_link_path(target)?;
    let full = resolve_link(before, &decoded)?;
    let mapped = moves.get(&full);
    if before == after && mapped.is_none() {
        return None;
    }
    let rewritten = relative_link(after, mapped.unwrap_or(&full));
    let rewritten = rewritten
        .replace('%', "%25")
        .replace('#', "%23")
        .replace('?', "%3F");
    if angle
        || rewritten
            .chars()
            .any(|chr| chr.is_whitespace() || matches!(chr, '(' | ')'))
    {
        Some(format!("<{rewritten}{suffix}>"))
    } else {
        Some(format!("{rewritten}{suffix}"))
    }
}

fn decode_link_path(target: &str) -> Option<String> {
    let mut remaining = target.bytes();
    let mut decoded = Vec::with_capacity(target.len());
    while let Some(byte) = remaining.next() {
        if byte == b'%' {
            let high = char::from(remaining.next()?).to_digit(16)?;
            let low = char::from(remaining.next()?).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
        } else if byte == b'\\' {
            let escaped = remaining.next()?;
            if !escaped.is_ascii_punctuation() && escaped != b' ' {
                return None;
            }
            decoded.push(escaped);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

fn rewrite_links(
    text: &str,
    before: &str,
    after: &str,
    moves: &BTreeMap<String, String>,
) -> String {
    let mut output = String::with_capacity(text.len());
    let mut fence = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let open = trimmed
            .as_bytes()
            .first()
            .copied()
            .filter(|byte| matches!(byte, b'`' | b'~'));
        if let Some(marker) = open {
            let count = trimmed.bytes().take_while(|&byte| byte == marker).count();
            if count >= 3 {
                match fence {
                    None => fence = Some((marker, count)),
                    Some((opened, minimum)) if marker == opened && count >= minimum => fence = None,
                    _ => {}
                }
                output.push_str(line);
                continue;
            }
        }
        if fence.is_some() || line.starts_with(['\t']) || line.starts_with("    ") {
            output.push_str(line);
            continue;
        }
        let bytes = line.as_bytes();
        let mut cursor = 0;
        let mut segment = 0;
        let mut code = 0;
        while cursor < bytes.len() {
            if bytes[cursor] == b'`' {
                let count = bytes[cursor..]
                    .iter()
                    .take_while(|&&byte| byte == b'`')
                    .count();
                if code == 0 {
                    code = count;
                } else if code == count {
                    code = 0;
                }
                cursor += count;
                continue;
            }
            if bytes[cursor] == b'\\' {
                cursor += 2;
                continue;
            }
            if code == 0 && bytes[cursor..].starts_with(b"](") {
                let start = cursor + 2;
                if let Some((end, next)) = line_destination(line, start) {
                    if let Some(replacement) =
                        rewrite_destination(&line[start..end], before, after, moves)
                    {
                        output.push_str(&line[segment..start]);
                        output.push_str(&replacement);
                        segment = end;
                    }
                    cursor = next;
                    continue;
                }
            }
            cursor += 1;
        }
        output.push_str(&line[segment..]);
    }
    output
}

#[allow(dead_code)]
pub(crate) fn import_checkpoint(
    repo: &str,
    doc_dir: &str,
    legacy_worktree: &Path,
    legacy_sha: &str,
    base_sha: &str,
    paths: &[String],
    backup: &Snapshot,
) -> Result<(), String> {
    import_checkpoint_classified(
        repo,
        doc_dir,
        legacy_worktree,
        legacy_sha,
        base_sha,
        paths,
        backup,
        &BTreeMap::new(),
    )
}

pub(crate) fn import_checkpoint_classified(
    repo: &str,
    doc_dir: &str,
    legacy_worktree: &Path,
    legacy_sha: &str,
    base_sha: &str,
    paths: &[String],
    backup: &Snapshot,
    destinations: &BTreeMap<String, String>,
) -> Result<(), String> {
    let (root, _) = document_root(repo, doc_dir)?;
    same_location(backup, &root, doc_dir)?;
    if !valid_sha(base_sha) || !valid_sha(legacy_sha) {
        return Err("旧文档缺少有效的提交版本".into());
    }
    let legacy = legacy_worktree
        .canonicalize()
        .map_err(|e| error("旧草稿目录不可用", legacy_worktree, e))?;
    if legacy == root || !legacy.is_dir() {
        return Err("旧草稿目录无效".into());
    }
    let legacy = legacy.to_str().ok_or("旧草稿目录不是有效的 UTF-8")?;
    let paths = paths.iter().collect::<BTreeSet<_>>();
    if destinations.keys().any(|source| !paths.contains(source)) {
        return Err("文档分类包含旧草稿未生成的文件".into());
    }
    let mut target_names = BTreeSet::new();
    let mut plans = Vec::new();
    let markdown = |path: &str| {
        path.rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("md"))
    };
    for relative in paths {
        let destination = destinations.get(relative).unwrap_or(relative);
        if !markdown(relative) || !markdown(destination) {
            return Err(format!("旧草稿路径不是 Markdown：{relative}"));
        }
        if !within_docs(doc_dir, relative) || !target_names.insert(destination.to_lowercase()) {
            return Err(format!("旧草稿分类目录无效或文件名冲突：{destination}"));
        }
        let path = doc_file(&root, doc_dir, destination)?;
        let draft = read_checkpoint_file(legacy, legacy_sha, relative)?;
        let current = bytes(&path)?;
        if relative != destination {
            if draft.is_none()
                || read_checkpoint_file(repo, base_sha, relative)?.is_some()
                || stored_bytes(backup, relative)?.is_some()
                || bytes(&doc_file(&root, doc_dir, relative)?)?.is_some()
            {
                return Err(format!(
                    "只能归类旧草稿新增且尚未写入工作区的文档：{relative}"
                ));
            }
        }
        let draft = draft
            .map(|draft| {
                let text = std::str::from_utf8(&draft)
                    .ok()
                    .filter(|text| !text.contains('\0'))
                    .ok_or_else(|| format!("旧草稿内容不是 UTF-8 Markdown：{relative}"))?;
                let bytes = if destinations.is_empty() {
                    draft
                } else {
                    rewrite_links(text, relative, destination, destinations).into_bytes()
                };
                if bytes.len() as u64 > TEXT_LIMIT {
                    return Err(format!("旧草稿超过恢复上限（4 MiB）：{relative}"));
                }
                Ok(bytes)
            })
            .transpose()?;
        if current == draft {
            continue;
        }
        let expected = current.as_deref().map(Fingerprint::bytes);
        let original = stored_bytes(backup, destination)?;
        let base = read_checkpoint_file(repo, base_sha, destination)?;
        if current != original || !equivalent_text(base.as_deref(), current.as_deref()) {
            return Err(format!(
                "旧草稿与本地文档改动冲突，请人工核对：{destination}"
            ));
        }
        if relative != destination && (current.is_some() || base.is_some()) {
            return Err(format!("旧草稿分类目标已存在：{destination}"));
        }
        plans.push(WritePlan {
            relative: destination.clone(),
            expected,
            bytes: draft,
        });
    }
    for plan in plans {
        apply_write(&root, doc_dir, plan)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf, PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "reverse-doc-files-test-{}-{}",
                std::process::id(),
                NEXT_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            let repo = path.join("repo");
            Self(path, repo)
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }

        fn repo(&self) -> &str {
            self.1.to_str().unwrap()
        }

        fn git(&self, args: &[&str]) -> String {
            self.git_at(&self.1, args)
        }

        fn git_at(&self, cwd: &Path, args: &[&str]) -> String {
            let output = std::process::Command::new("git")
                .current_dir(cwd)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        }

        fn legacy(&self) -> (String, String) {
            fs::create_dir(self.0.join("repo")).unwrap();
            self.git(&["init", "-b", "main"]);
            self.git(&["config", "user.name", "Docs Test"]);
            self.git(&["config", "user.email", "docs@example.test"]);
            self.git(&["config", "commit.gpgsign", "false"]);
            self.git(&["config", "core.autocrlf", "false"]);
            self.write("repo/docs/edit.md", b"original\n");
            self.write("repo/docs/remove.md", b"old content\n");
            self.git(&["add", "."]);
            self.git(&["commit", "-m", "base"]);
            let base = self.git(&["rev-parse", "HEAD"]);
            let old = self.0.join("legacy");
            self.git(&["worktree", "add", "--detach", old.to_str().unwrap()]);
            self.write("legacy/docs/edit.md", b"draft\n");
            self.write("legacy/docs/new.md", b"new\n");
            fs::remove_file(old.join("docs/remove.md")).unwrap();
            self.git_at(&old, &["add", "--all"]);
            self.git_at(&old, &["commit", "-m", "checkpoint"]);
            let checkpoint = self.git_at(&old, &["rev-parse", "HEAD"]);
            self.write("legacy/docs/edit.md", b"unfinished\n");
            (base, checkpoint)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn self_check_reads_live_edits_without_overwriting_the_start_checkpoint() {
        let f = Fixture::new();
        f.write("repo/doc/a.md", b"initial");
        let before = snapshot(f.repo(), "doc", &f.0.join("storage")).unwrap();
        f.write("repo/doc/a.md", b"entry@123:L1");
        let mut citations = String::new();
        let state = before.live_citations(&mut citations).unwrap();
        assert!(!state.markdown.is_empty());
        assert_eq!(state.changed.len(), 1);
        assert!(citations.contains("entry@123:L1"));
        assert_eq!(
            stored_bytes(&before, "doc/a.md").unwrap().unwrap(),
            b"initial"
        );
    }

    #[test]
    fn saved_bytes_preserve_dirty_docs_additions_renames_and_completed_diffs() {
        let fixture = Fixture::new();
        fixture.write("repo/docs/dirty.md", b"existing local edits\n");
        fixture.write("repo/docs/moved.md", b"move this\n");
        fixture.write("repo/docs/image.png", b"image\0\xff");
        fixture.write("repo/code.rs", b"outside");
        let store = fixture.0.join("snapshot-store");
        let initial = snapshot(fixture.repo(), "docs", &store).unwrap();
        assert_eq!(snapshot(fixture.repo(), "docs", &store).unwrap(), initial);
        fixture.write("repo/docs/dirty.md", b"after generation\n");
        fixture.write("repo/docs/added.md", b"added\n");
        fixture.write("repo/code.rs", b"outside edited");
        fs::rename(
            fixture.0.join("repo/docs/moved.md"),
            fixture.0.join("repo/docs/renamed.md"),
        )
        .unwrap();
        let paths = [
            "docs/added.md",
            "docs/dirty.md",
            "docs/moved.md",
            "docs/renamed.md",
        ];
        assert_eq!(changed(fixture.repo(), "docs", &initial).unwrap(), paths);
        let final_state = snapshot(fixture.repo(), "docs", &store).unwrap();
        assert_eq!(snapshot_changes(&initial, &final_state).unwrap(), paths);
        let initial_bytes = serde_json::to_vec(&initial).unwrap();
        let restored: Snapshot = serde_json::from_slice(&initial_bytes).unwrap();
        assert_eq!(restored, initial);
        fixture.write("repo/docs/dirty.md", b"external edit\n");
        assert_eq!(
            changed(fixture.repo(), "docs", &final_state).unwrap(),
            ["docs/dirty.md"]
        );
        let stored_diff = snapshot_diff(&initial, &final_state, "docs/dirty.md").unwrap();
        assert!(stored_diff.contains("-existing local edits"));
        assert!(stored_diff.contains("+after generation"));
        assert!(!stored_diff.contains("external edit"));
        assert!(diff(fixture.repo(), "docs", &initial, "docs/dirty.md")
            .unwrap()
            .contains("+external edit"));
        assert!(snapshot_diff(&initial, &final_state, "docs/added.md")
            .unwrap()
            .starts_with("--- /dev/null"));
        assert!(snapshot_diff(&initial, &final_state, "docs/moved.md")
            .unwrap()
            .contains("+++ /dev/null"));
        assert!(diff(fixture.repo(), "docs", &initial, "docs/../code.rs").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn snapshot_excludes_nested_junctions_and_rejects_root_junctions() {
        let fixture = Fixture::new();
        fixture.write("repo/docs/guide.md", b"in scope\n");
        fixture.write("outside/private.md", b"out of scope\n");
        let outside = fixture.0.join("outside");
        let nested = fixture.0.join("repo/docs/alias");
        let top = fixture.0.join("repo/root-alias");
        for link in [&nested, &top] {
            let script = "New-Item -ItemType Junction -Path $env:REVERSE_DOC_TEST_LINK -Target $env:REVERSE_DOC_TEST_TARGET -ErrorAction Stop | Out-Null";
            let output = std::process::Command::new("powershell.exe")
                .args(["-NonInteractive", "-NoProfile", "-Command", script])
                .env("REVERSE_DOC_TEST_LINK", link)
                .env("REVERSE_DOC_TEST_TARGET", &outside)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let store = fixture.0.join("snapshot-store");
        let saved = snapshot(fixture.repo(), "docs", &store).unwrap();
        assert_eq!(saved.files.keys().collect::<Vec<_>>(), ["docs/guide.md"]);
        assert!(snapshot(fixture.repo(), "root-alias", &store).is_err());
        assert!(diff(fixture.repo(), "docs", &saved, "docs/alias/private.md").is_err());
        fs::remove_dir(&nested).unwrap();
        fs::remove_dir(&top).unwrap();
        assert_eq!(
            fs::read(outside.join("private.md")).unwrap(),
            b"out of scope\n"
        );
    }

    #[test]
    fn import_preflights_all_paths_and_retries_when_already_materialized() {
        let fixture = Fixture::new();
        let (sha, checkpoint) = fixture.legacy();
        let worktree = fixture.0.join("legacy");
        let paths = [
            "docs/edit.md".into(),
            "docs/new.md".into(),
            "docs/remove.md".into(),
        ];
        fixture.write("repo/docs/remove.md", b"my local notes\n");
        let backup = snapshot(fixture.repo(), "docs", &fixture.0.join("conflict-backup")).unwrap();
        assert!(import_checkpoint(
            fixture.repo(),
            "docs",
            &worktree,
            &checkpoint,
            &sha,
            &paths,
            &backup
        )
        .unwrap_err()
        .contains("docs/remove.md"));
        assert_eq!(
            fs::read(fixture.0.join("repo/docs/edit.md")).unwrap(),
            b"original\n"
        );
        assert!(!fixture.0.join("repo/docs/new.md").exists());
        fixture.write("repo/docs/remove.md", b"old content\r\n");
        let backup = snapshot(fixture.repo(), "docs", &fixture.0.join("import-backup")).unwrap();
        import_checkpoint(
            fixture.repo(),
            "docs",
            &worktree,
            &checkpoint,
            &sha,
            &paths,
            &backup,
        )
        .unwrap();
        import_checkpoint(
            fixture.repo(),
            "docs",
            &worktree,
            &checkpoint,
            &sha,
            &paths,
            &backup,
        )
        .unwrap();
        assert_eq!(
            fs::read(fixture.0.join("repo/docs/edit.md")).unwrap(),
            b"draft\n"
        );
        assert_eq!(
            fs::read(fixture.0.join("repo/docs/new.md")).unwrap(),
            b"new\n"
        );
        assert!(!fixture.0.join("repo/docs/remove.md").exists());
        assert_eq!(
            fs::read(fixture.0.join("legacy/docs/edit.md")).unwrap(),
            b"unfinished\n"
        );
        assert!(diff(fixture.repo(), "docs", &backup, "docs/remove.md")
            .unwrap()
            .contains("-old content"));
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), sha);
    }

    #[test]
    fn import_detects_an_edit_after_snapshot_even_if_git_base_still_matches() {
        let fixture = Fixture::new();
        let (sha, checkpoint) = fixture.legacy();
        fixture.write("repo/docs/edit.md", b"user edit\n");
        let backup = snapshot(fixture.repo(), "docs", &fixture.0.join("storage")).unwrap();
        fixture.write("repo/docs/edit.md", b"original\n");
        assert!(import_checkpoint(
            fixture.repo(),
            "docs",
            &fixture.0.join("legacy"),
            &checkpoint,
            &sha,
            &["docs/edit.md".into()],
            &backup
        )
        .is_err());
        assert_eq!(
            fs::read(fixture.0.join("repo/docs/edit.md")).unwrap(),
            b"original\n"
        );
    }

    #[test]
    fn portal_resume_freezes_only_a_checked_host_receipt() {
        let fixture = Fixture::new();
        let file = "docs/index.html";
        let source = "docs/releases.md";
        fixture.write("repo/docs/index.html", b"<script>\nvar DATA = {};\ndocument.getElementById('docs-data').textContent = JSON.stringify(DATA);\ncontentEl.innerHTML = mdRender(changelog.markdown, -1);\n</script>");
        fixture.git(&["init", "-b", "main"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture.git(&["add", "."]);
        fixture.git(&[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@local",
            "commit",
            "-m",
            "initial",
        ]);
        let base = fixture.git(&["rev-parse", "HEAD"]);
        let storage = fixture.0.join("storage");
        let before = snapshot(fixture.repo(), "docs", &storage).unwrap();
        let markdown = "## v1.1 · Current\nChanged search";
        let draft = before.tracked_write(source, markdown, None).unwrap();
        let old = serde_json::to_value(&draft).unwrap();
        assert!(old.get("portal").is_none());
        let resumed: Snapshot = serde_json::from_value(old).unwrap();
        let sha = resumed.tracked_markdown(source).unwrap().unwrap().1;
        assert!(resumed.tracked_write(file, "arbitrary", None).is_err());
        assert!(resumed
            .sync_portal(&before, &base, source, "stale", 2, 2)
            .is_err());
        assert!(resumed
            .sync_portal(&before, &base, source, &sha, 2, 3)
            .is_err());
        let (updated, version) = resumed
            .sync_portal(&before, &base, source, &sha, 2, 2)
            .unwrap();
        assert_eq!(version, "v1.1");
        assert_eq!(
            updated
                .sync_portal(&before, &base, source, &sha, 2, 2)
                .unwrap()
                .0,
            updated
        );
        updated.check_portal_source().unwrap();
        let freeze =
            |view: &Snapshot| freeze_delivery(fixture.repo(), "docs", &before, view, None, None);
        let approved = freeze(&updated).unwrap();
        assert_eq!(approved.paths.len(), 2);
        assert_eq!(
            approved.paths[file],
            Some(fs::read(fixture.1.join(file)).unwrap())
        );
        approved.verify(fixture.repo(), "docs").unwrap();
        assert!(freeze(&snapshot(fixture.repo(), "docs", &storage).unwrap()).is_err());
        let stale = updated
            .tracked_write(source, "## v1.1 · Current\nChanged again", Some(markdown))
            .unwrap();
        assert!(stale.check_portal_source().is_err() && freeze(&stale).is_err());
        fixture.write("repo/docs/index.html", b"edited by developer");
        assert!(updated
            .sync_portal(&before, &base, source, &sha, 2, 2)
            .is_err());
        assert!(freeze(&updated).is_err() && approved.verify(fixture.repo(), "docs").is_err());
        assert_eq!(
            fs::read(fixture.1.join(file)).unwrap(),
            b"edited by developer"
        );
    }

    #[test]
    fn tracked_writes_compare_the_live_and_captured_bytes() {
        let fixture = Fixture::new();
        let storage = fixture.0.join("storage");
        fixture.write("repo/docs/guide.md", b"before\r\n");
        let before = snapshot(fixture.repo(), "docs", &storage).unwrap();
        assert_eq!(
            before.tracked_markdown("docs/guide.md").unwrap(),
            Some((
                "before\r\n".into(),
                Fingerprint::bytes(b"before\r\n").sha256,
            ))
        );
        assert!(before.tracked_markdown("other/guide.md").is_err());
        assert!(before.tracked_markdown("docs/new.md").unwrap().is_none());
        assert!(before
            .tracked_write("docs/guide.md", "replacement", Some("before\n"))
            .is_err());
        assert!(before
            .tracked_write("docs/guide.md", "replacement", None)
            .is_err());
        fixture.write("repo/docs/guide.md", b"manual\r\n");
        assert!(before
            .tracked_write("docs/guide.md", "replacement", Some("before\r\n"))
            .is_err());
        assert_eq!(
            fs::read(fixture.1.join("docs/guide.md")).unwrap(),
            b"manual\r\n"
        );
        fixture.write("repo/docs/guide.md", b"before\r\n");
        let after = before
            .tracked_write("docs/guide.md", "replacement", Some("before\r\n"))
            .unwrap();
        let after = after
            .tracked_write("docs/topic/new.md", "new content", None)
            .unwrap();
        assert!(changed(fixture.repo(), "docs", &after).unwrap().is_empty());
        assert_eq!(
            stored_bytes(&after, "docs/guide.md").unwrap(),
            Some(b"replacement".to_vec())
        );
        assert_eq!(
            stored_bytes(&after, "docs/topic/new.md").unwrap(),
            Some(b"new content".to_vec())
        );
        #[cfg(windows)]
        {
            let linked = fixture.0.join("developer-file.txt");
            fs::hard_link(fixture.1.join("docs/guide.md"), &linked).unwrap();
            assert!(after
                .tracked_write("docs/guide.md", "unwanted", Some("replacement"))
                .is_err());
            assert_eq!(fs::read(linked).unwrap(), b"replacement");
        }
        fixture.write("repo/docs/manual.md", b"untracked developer file");
        assert!(after
            .tracked_write("docs/manual.md", "new content", None)
            .is_err());
        assert_eq!(
            changed(fixture.repo(), "docs", &after).unwrap(),
            ["docs/manual.md"]
        );
        assert_eq!(
            fs::read(fixture.1.join("docs/manual.md")).unwrap(),
            b"untracked developer file"
        );
    }

    #[test]
    fn delivery_uses_reviewed_bytes_and_only_reuses_its_own_daily_log() {
        let fixture = Fixture::new();
        let storage = fixture.0.join("storage");
        let log = "docs/updates/2026-12-04.md";
        fixture.write("repo/docs/guide.md", b"before\n");
        let before = snapshot(fixture.repo(), "docs", &storage).unwrap();
        fixture.write("repo/docs/guide.md", b"approved\r\n");
        let reviewed = snapshot(fixture.repo(), "docs", &storage).unwrap();
        let daily = Some(("2026-12-04", "run-a", "Host summary"));

        fixture.write("repo/docs/guide.md", b"outside edit\n");
        assert!(freeze_delivery(fixture.repo(), "docs", &before, &reviewed, daily, None).is_err());
        assert!(!fixture.1.join(log).exists());

        fixture.write("repo/docs/guide.md", b"approved\r\n");
        let delivery =
            freeze_delivery(fixture.repo(), "docs", &before, &reviewed, daily, None).unwrap();
        assert_eq!(
            delivery.paths["docs/guide.md"].as_deref(),
            Some(b"approved\r\n".as_slice())
        );
        let output = fs::read(fixture.1.join(log)).unwrap();
        assert_eq!(delivery.paths[log].as_deref(), Some(output.as_slice()));
        assert!(String::from_utf8_lossy(&output).contains("Host summary"));
        delivery.verify(fixture.repo(), "docs").unwrap();

        let resumed = freeze_delivery(
            fixture.repo(),
            "docs",
            &before,
            &delivery.reviewed,
            daily,
            delivery.daily.as_ref(),
        )
        .unwrap();
        assert_eq!(resumed.paths, delivery.paths);
        fixture.write(&format!("repo/{log}"), b"manual edit\n");
        assert!(delivery.verify(fixture.repo(), "docs").is_err());
        assert_eq!(fs::read(fixture.1.join(log)).unwrap(), b"manual edit\n");
    }

    #[test]
    fn delivery_rejects_author_generated_daily_log_and_non_markdown() {
        let fixture = Fixture::new();
        let storage = fixture.0.join("storage");
        fixture.write("repo/docs/guide.md", b"before\n");
        let before = snapshot(fixture.repo(), "docs", &storage).unwrap();
        fixture.write("repo/docs/guide.md", b"approved\n");
        fixture.write("repo/docs/updates/2026-12-04.md", b"author entry\n");
        let reviewed = snapshot(fixture.repo(), "docs", &storage).unwrap();
        let daily = Some(("2026-12-04", "run-a", "Host summary"));
        assert!(freeze_delivery(fixture.repo(), "docs", &before, &reviewed, daily, None).is_err());
        fs::remove_file(fixture.1.join("docs/updates/2026-12-04.md")).unwrap();
        fixture.write("repo/docs/unreviewed.txt", b"outside review\n");
        let reviewed = snapshot(fixture.repo(), "docs", &storage).unwrap();
        assert!(freeze_delivery(fixture.repo(), "docs", &before, &reviewed, daily, None).is_err());
    }

    #[test]
    fn daily_entry_retry_preserves_prior_notes_and_uses_run_identity() {
        let fixture = Fixture::new();
        let path = fixture.0.join("repo/docs/updates/2026-12-04.md");
        fixture.write(
            "repo/docs/updates/2026-12-04.md",
            b"# Existing notes\r\n\r\nManual note\r\n",
        );
        append_daily(
            fixture.repo(),
            "docs",
            "2026-12-04",
            "run-a",
            "- First entry",
        )
        .unwrap();
        let once = fs::read(&path).unwrap();
        assert!(once.starts_with(b"# Existing notes\r\n\r\nManual note\r\n"));
        append_daily(
            fixture.repo(),
            "docs",
            "2026-12-04",
            "run-a",
            "- Changed retry summary",
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), once);
        append_daily(
            fixture.repo(),
            "docs",
            "2026-12-04",
            "run-b",
            "- Second entry",
        )
        .unwrap();
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("- Second entry"));
    }

    #[test]
    fn daily_entry_preserves_unreadable_and_over_limit_files() {
        let fixture = Fixture::new();
        let relative = "repo/docs/updates/2026-12-04.md";
        let path = fixture.0.join(relative);
        fixture.write(relative, b"invalid\xff\n");
        assert!(append_daily(fixture.repo(), "docs", "2026-12-04", "run-a", "write").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"invalid\xff\n");
        let large = vec![b'a'; TEXT_LIMIT as usize];
        fixture.write(relative, &large);
        assert!(append_daily(fixture.repo(), "docs", "2026-12-04", "run-a", "write").is_err());
        assert_eq!(fs::read(&path).unwrap(), large);
        assert!(append_daily(fixture.repo(), "docs", "2026-02-30", "run-a", "write").is_err());
        assert!(append_daily(fixture.repo(), "docs", "2026-2-03", "run-a", "write").is_err());
        assert!(append_daily(fixture.repo(), "docs", "2026-12-04", "run\n-a", "write").is_err());
    }

    #[test]
    fn classification_rebases_inline_links_in_both_directions() {
        let moves = BTreeMap::from([(
            "docs/报价 (API).md".into(),
            "docs/询报价（龙虾）/报价 (API).md".into(),
        )]);
        let existing = "[rel](../报价 (API).md#foo) [外链](https://example.test/foo.md)\n`[例](../报价 (API).md)`\n";
        assert_eq!(rewrite_links(existing, "docs/分类/index.md", "docs/分类/index.md", &moves),
            "[rel](<../询报价（龙虾）/报价 (API).md#foo>) [外链](https://example.test/foo.md)\n`[例](../报价 (API).md)`\n");
        let moved_file = "[根](README.md) [分类](<分类/index.md?q=x#f> \"title\")\n```md\n[例](README.md)\n```\n";
        assert_eq!(rewrite_links(moved_file, "docs/报价 (API).md", "docs/询报价（龙虾）/报价 (API).md", &moves),
            "[根](../README.md) [分类](<../分类/index.md?q=x#f> \"title\")\n```md\n[例](README.md)\n```\n");
    }

    #[test]
    fn classified_import_applies_moved_files_and_indexes_together() {
        let fixture = Fixture::new();
        let (base, _) = fixture.legacy();
        let old = fixture.0.join("legacy");
        fixture.write("legacy/docs/edit.md", b"See [draft](new.md#plan).\n");
        fixture.write("legacy/docs/new.md", b"Back to [index](edit.md).\n");
        fixture.git_at(&old, &["add", "--all"]);
        fixture.git_at(&old, &["commit", "-m", "classification fixture"]);
        let checkpoint = fixture.git_at(&old, &["rev-parse", "HEAD"]);
        let moves = BTreeMap::from([("docs/new.md".into(), "docs/分类/new.md".into())]);
        let paths = ["docs/edit.md".into(), "docs/new.md".into()];
        let storage = fixture.0.join("storage");
        fixture.write("repo/docs/分类/new.md", b"user document\n");
        let conflict = snapshot(fixture.repo(), "docs", &storage).unwrap();
        let import = |backup| {
            import_checkpoint_classified(
                fixture.repo(),
                "docs",
                &old,
                &checkpoint,
                &base,
                &paths,
                backup,
                &moves,
            )
        };
        assert!(import(&conflict).unwrap_err().contains("docs/分类/new.md"));
        assert_eq!(
            fs::read(fixture.0.join("repo/docs/edit.md")).unwrap(),
            b"original\n"
        );
        assert_eq!(
            fs::read(fixture.0.join("repo/docs/分类/new.md")).unwrap(),
            b"user document\n"
        );
        fs::remove_file(fixture.0.join("repo/docs/分类/new.md")).unwrap();
        let backup = snapshot(fixture.repo(), "docs", &storage).unwrap();
        import(&backup).unwrap();
        import(&backup).unwrap();
        assert!(!fixture.0.join("repo/docs/new.md").exists());
        assert_eq!(
            fs::read_to_string(fixture.0.join("repo/docs/edit.md")).unwrap(),
            "See [draft](分类/new.md#plan).\n"
        );
        assert_eq!(
            fs::read_to_string(fixture.0.join("repo/docs/分类/new.md")).unwrap(),
            "Back to [index](../edit.md).\n"
        );
    }
}
