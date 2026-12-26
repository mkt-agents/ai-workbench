//! Versioned capability catalog for imported directory skills.
use crate::im_codex_files::safe_components;
use crate::wecom_source_hints::{checked, handle_inside, linked};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const FILES_LIMIT: usize = 512;
const FILE_LIMIT: usize = 2 * 1024 * 1024;
const REFERENCE_LIMIT: usize = 64 * 1024;
const BUNDLE_LIMIT: usize = 24 * 1024 * 1024;
const SKILL_LIMIT: usize = 32;
const CATALOG_LIMIT: usize = 256;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ScriptParameter {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub required: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ScriptEntry {
    pub id: String,
    pub label: String,
    pub script_path: String,
    pub python_path: String,
    #[serde(default)]
    pub fixed_args: Vec<String>,
    #[serde(default)]
    pub parameters: Vec<ScriptParameter>,
    #[serde(default)]
    pub connector_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ManagedSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub enabled: bool,
    pub files: BTreeMap<String, String>,
    pub dependencies: Vec<String>,
    pub entries: Vec<ScriptEntry>,
    bundle: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequest {
    pub source_path: String,
    pub expected_fingerprint: String,
    pub expected_revision: u64,
    #[serde(default)]
    pub replace_ids: Vec<String>,
    pub workspace_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRequest {
    pub id: String,
    pub version: String,
    pub expected_revision: u64,
    pub enabled: Option<bool>,
    entries: Option<Vec<ScriptEntry>>,
    #[serde(default)]
    remove: bool,
    #[serde(default)]
    detach: bool,
    pub workspace_path: Option<String>,
}

#[derive(Deserialize)]
struct Header {
    name: String,
    description: String,
    #[serde(default, rename = "workbench-dependencies")]
    dependencies: Vec<String>,
}

struct SourceFile {
    bytes: Vec<u8>,
    hash: String,
}

struct SourceSkill {
    name: String,
    description: String,
    files: BTreeMap<String, SourceFile>,
    dependencies: BTreeSet<String>,
}

pub(crate) struct Import {
    source_path: String,
    fingerprint: String,
    manifest_verified: bool,
    skills: Vec<SourceSkill>,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn random_id() -> String {
    let bytes: [u8; 16] = rand::random();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && safe_components(Path::new(value))
}

fn relative(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 350
        && !value.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
        && value.split('/').count() <= 13
        && value.split('/').all(|part| {
            let stem = part
                .split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let device = ["com", "lpt"].iter().any(|p| {
                stem.strip_prefix(p).is_some_and(|n| {
                    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "¹", "²", "³"].contains(&n)
                })
            });
            !device && !matches!(part, "" | "." | "..") && safe_components(Path::new(part))
        })
}

fn available_dir(path: &Path) -> Result<PathBuf, String> {
    let error = "请选择存在的本机普通目录，目录链接与网络路径不可用";
    if !path.is_absolute() || !safe_components(path) {
        return Err(error.into());
    }
    let canonical = path.canonicalize().map_err(|_| error)?;
    if !canonical.is_dir() || checked(&canonical, path).as_ref() != Some(&canonical) {
        return Err(error.into());
    }
    Ok(canonical)
}

fn split_entry(raw: &str) -> Result<(Header, &str), String> {
    let raw = raw.trim_start_matches('\u{feff}');
    let mut lines = raw.split_inclusive('\n');
    let first = lines
        .next()
        .filter(|line| line.trim_end() == "---")
        .ok_or("SKILL.md 缺少 YAML 元信息")?;
    let mut end = first.len();
    for line in lines {
        if line.trim_end() == "---" {
            let header = serde_yaml::from_str::<Header>(&raw[first.len()..end])
                .map_err(|_| "SKILL.md 的 YAML 元信息无效")?;
            return Ok((header, &raw[end + line.len()..]));
        }
        end += line.len();
        if end > 8192 {
            return Err("SKILL.md 的 YAML 元信息超过大小上限".into());
        }
    }
    Err("SKILL.md 的 YAML 元信息未闭合".into())
}

fn single_link(file: &fs::File) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.is_ok()
            && info.nNumberOfLinks == 1
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        file.metadata().is_ok_and(|meta| meta.nlink() == 1)
    }
}

fn read_source(root: &Path, path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let error = || {
        format!(
            "文件不可读、超过大小上限或包含链接：{}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )
    };
    if checked(root, path).as_deref() != Some(path) {
        return Err(error());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .share_mode(FILE_SHARE_READ.0);
    }
    let file = options.open(path).map_err(|_| error())?;
    let metadata = file.metadata().map_err(|_| error())?;
    if !metadata.is_file()
        || linked(&metadata)
        || metadata.len() > limit as u64
        || !single_link(&file)
        || !handle_inside(&file, root, path)
    {
        return Err(error());
    }
    let mut bytes = Vec::new();
    (&file)
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| error())?;
    if bytes.len() > limit || !handle_inside(&file, root, path) {
        return Err(error());
    }
    Ok(bytes)
}

#[derive(Default)]
struct Budget {
    entries: usize,
    bytes: usize,
}

fn children(path: &Path) -> Result<Vec<PathBuf>, String> {
    let mut entries = fs::read_dir(path)
        .map_err(|_| "无法读取技能目录")?
        .take(FILES_LIMIT + 1)
        .map(|item| item.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "无法枚举技能目录")?;
    if entries.len() > FILES_LIMIT {
        return Err("技能目录项目过多".into());
    }
    entries.sort();
    Ok(entries)
}

fn walk(
    root: &Path,
    dir: &Path,
    budget: &mut Budget,
    files: &mut BTreeMap<String, SourceFile>,
    names: &mut BTreeSet<String>,
) -> Result<(), String> {
    if checked(root, dir).as_deref() != Some(dir) {
        return Err("技能目录包含链接".into());
    }
    for path in children(dir)? {
        budget.entries += 1;
        if budget.entries > FILES_LIMIT {
            return Err("技能包文件和目录总数超过上限".into());
        }
        let name = path
            .strip_prefix(root)
            .map_err(|_| "技能文件越界")?
            .to_str()
            .ok_or("技能文件名必须可表示为 Unicode")?
            .replace('\\', "/");
        if name == "SHA256SUMS" {
            continue;
        }
        if !relative(&name) || !names.insert(name.to_lowercase()) {
            return Err(format!("技能文件名无效或重复：{name}"));
        }
        let meta = fs::symlink_metadata(&path).map_err(|_| "技能文件已变化")?;
        if linked(&meta) {
            return Err(format!("技能包含链接：{name}"));
        }
        if meta.is_dir() {
            walk(root, &path, budget, files, names)?;
        } else if meta.is_file() {
            let bytes = read_source(root, &path, (BUNDLE_LIMIT - budget.bytes).min(FILE_LIMIT))?;
            budget.bytes += bytes.len();
            files.insert(
                name,
                SourceFile {
                    hash: digest(&bytes),
                    bytes,
                },
            );
        } else {
            return Err(format!("技能包含不支持的文件类型：{name}"));
        }
    }
    Ok(())
}

fn scan_skill(path: &Path, budget: &mut Budget) -> Result<SourceSkill, String> {
    let mut files = BTreeMap::new();
    walk(path, path, budget, &mut files, &mut BTreeSet::new())?;
    let entry = files.get("SKILL.md").ok_or("技能目录缺少 SKILL.md")?;
    let source = std::str::from_utf8(&entry.bytes).map_err(|_| "SKILL.md 必须使用 UTF-8")?;
    let (header, body) = split_entry(source)?;
    if !slug(&header.name) || path.file_name().and_then(|n| n.to_str()) != Some(&header.name) {
        return Err("SKILL.md 的技能名须与目录名一致，并使用小写字母、数字和连字符".into());
    }
    if source.len() > REFERENCE_LIMIT
        || body.trim().is_empty()
        || header.description.trim().is_empty()
        || header.description.chars().count() > 1024
    {
        return Err(format!("技能 {} 的说明或正文为空或超出上限", header.name));
    }
    if header.dependencies.len() > SKILL_LIMIT
        || header
            .dependencies
            .iter()
            .any(|name| !slug(name) || name == &header.name)
    {
        return Err(format!("技能 {} 的依赖名称无效", header.name));
    }
    Ok(SourceSkill {
        name: header.name,
        description: header.description,
        files,
        dependencies: header.dependencies.into_iter().collect(),
    })
}

fn verify_manifest(
    dir: &Path,
    expected: &BTreeMap<String, String>,
    selected: Option<&str>,
    strip_skills_prefix: bool,
) -> Result<bool, String> {
    let path = dir.join("SHA256SUMS");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("无法读取 SHA256SUMS".into()),
        Ok(_) => {}
    }
    let bytes = read_source(dir, &path, REFERENCE_LIMIT)?;
    let manifest = std::str::from_utf8(&bytes).map_err(|_| "SHA256SUMS 必须使用 UTF-8")?;
    let mut found = BTreeMap::new();
    let mut keys = BTreeSet::new();
    for line in manifest
        .trim_start_matches('\u{feff}')
        .lines()
        .filter(|line| !line.trim().is_empty())
    {
        let (hash, path) = line
            .split_once(char::is_whitespace)
            .ok_or("SHA256SUMS 记录格式无效")?;
        let hash = hash.to_ascii_lowercase();
        let path = path
            .trim_start()
            .strip_prefix('*')
            .unwrap_or(path.trim_start());
        let path = if strip_skills_prefix {
            path.strip_prefix("skills/").unwrap_or(path)
        } else {
            path
        };
        if !hex(&hash, 64) || !relative(path) || !keys.insert(path.to_lowercase()) {
            return Err("SHA256SUMS 存在无效或重复记录".into());
        }
        if selected.is_none_or(|name| path.split_once('/').is_some_and(|(part, _)| part == name)) {
            found.insert(path.to_owned(), hash);
        }
    }
    if &found != expected {
        return Err("SHA256SUMS 与技能文件不一致，请核对缺失、未列出或变化的文件".into());
    }
    Ok(true)
}

pub(crate) fn scan(source_path: &str) -> Result<Import, String> {
    let source = available_dir(Path::new(source_path))?;
    let single = fs::symlink_metadata(source.join("SKILL.md")).is_ok();
    let nested = !single && fs::symlink_metadata(source.join("skills")).is_ok();
    let (paths, manifests) = if single {
        let parent = source.parent();
        let envelope = parent
            .filter(|path| path.file_name().is_some_and(|n| n == "skills"))
            .and_then(Path::parent);
        (
            vec![source.clone()],
            parent
                .into_iter()
                .chain(envelope)
                .map(Path::to_path_buf)
                .collect::<Vec<_>>(),
        )
    } else if nested {
        let path = source.join("skills");
        if checked(&source, &path).as_ref() != Some(&path) || !path.is_dir() {
            return Err("skills 目录包含链接或不可用".into());
        }
        (children(&path)?, vec![source.clone(), path])
    } else {
        let parent = source
            .parent()
            .filter(|_| source.file_name().is_some_and(|n| n == "skills"));
        (
            children(&source)?,
            Some(source.as_path())
                .into_iter()
                .chain(parent)
                .map(Path::to_path_buf)
                .collect(),
        )
    };
    let mut budget = Budget::default();
    let mut skills = Vec::new();
    for path in paths {
        if !single && path.file_name().is_some_and(|n| n == "SHA256SUMS") {
            continue;
        }
        let meta = fs::symlink_metadata(&path).map_err(|_| "技能来源已变化")?;
        if !meta.is_dir() || linked(&meta) {
            return Err("请选择技能目录、skills 目录或含 skills 的交接根目录，链接不可用".into());
        }
        skills.push(scan_skill(&path, &mut budget)?);
        if skills.len() > SKILL_LIMIT {
            return Err("单个技能包的技能数超过上限".into());
        }
    }
    if skills.is_empty() {
        return Err("选中的目录没有可导入的技能".into());
    }
    let mut expected = BTreeMap::new();
    let sibling_files: BTreeSet<_> = skills
        .iter()
        .flat_map(|skill| {
            skill
                .files
                .keys()
                .map(|path| format!("{}/{path}", skill.name))
        })
        .collect();
    // Implicit references must name an imported file. An explicit YAML
    // declaration can also name a separately imported dependency.
    let reference = regex::Regex::new(r"(?:`([^`\s]+)`|\]\(([^\s)]+)\))")
        .expect("static skill reference pattern");
    for skill in &mut skills {
        for (path, file) in &skill.files {
            expected.insert(format!("{}/{path}", skill.name), file.hash.clone());
            if path.ends_with(".md") {
                if let Ok(text) = std::str::from_utf8(&file.bytes) {
                    for capture in reference.captures_iter(text) {
                        let Some(link) = capture.get(1).or_else(|| capture.get(2)) else {
                            continue;
                        };
                        let link = link.as_str();
                        let link = link.strip_prefix("../").unwrap_or(link);
                        let Some((name, _)) = link.split_once('/') else {
                            continue;
                        };
                        let reviewed_reference = skill.name == "steel-b1-prod-compensation"
                            && link == "steel-b1-e2e-test/references/audit.md";
                        if name != skill.name
                            && (sibling_files.contains(link) || reviewed_reference)
                        {
                            skill.dependencies.insert(name.into());
                        }
                    }
                }
            }
        }
        // The reviewed PMYS evidence script loads its sibling module dynamically.
        if skill.name == "steel-b1-prod-compensation"
            && skill
                .files
                .get("scripts/evidence.py")
                .and_then(|file| std::str::from_utf8(&file.bytes).ok())
                .is_some_and(|text| text.contains("pmys-skywalking-logs/scripts"))
        {
            skill.dependencies.insert("pmys-skywalking-logs".into());
        }
    }
    let mut manifest_verified = false;
    for skill in &skills {
        let dir = if single {
            source.clone()
        } else if nested {
            source.join("skills").join(&skill.name)
        } else {
            source.join(&skill.name)
        };
        let local = skill
            .files
            .iter()
            .map(|(path, file)| (path.clone(), file.hash.clone()))
            .collect();
        manifest_verified |= verify_manifest(&dir, &local, None, false)?;
    }
    for dir in manifests {
        manifest_verified |= verify_manifest(
            &dir,
            &expected,
            single.then(|| skills[0].name.as_str()),
            true,
        )?;
    }
    let dependencies: Vec<_> = skills
        .iter()
        .map(|skill| (&skill.name, &skill.dependencies))
        .collect();
    let fingerprint = digest(
        &serde_json::to_vec(&(manifest_verified, expected, dependencies))
            .map_err(|e| e.to_string())?,
    );
    Ok(Import {
        source_path: source_path.into(),
        fingerprint,
        manifest_verified,
        skills,
    })
}

pub(crate) fn packages(workspace: &Value) -> Result<Vec<ManagedSkill>, String> {
    let Some(raw) = workspace.get("skillPackages") else {
        return Ok(Vec::new());
    };
    let skills: Vec<ManagedSkill> =
        serde_json::from_value(raw.clone()).map_err(|_| "目录技能记录损坏")?;
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    if skills.len() > CATALOG_LIMIT
        || skills.iter().any(|skill| {
            !slug(&skill.name)
                || !skill
                    .id
                    .strip_prefix("package-")
                    .is_some_and(|id| hex(id, 32))
                || !hex(&skill.bundle, 32)
                || !hex(&skill.version, 32)
                || !names.insert(&skill.name)
                || !ids.insert(&skill.id)
                || !skill.files.contains_key("SKILL.md")
                || skill.files.len() > FILES_LIMIT
                || skill
                    .files
                    .iter()
                    .any(|(name, hash)| !relative(name) || !hex(hash, 64))
        })
    {
        return Err("目录技能记录无效".into());
    }
    Ok(skills)
}

pub(crate) fn bound_packages(
    workspace: &Value,
    profile: &Value,
) -> Result<Vec<ManagedSkill>, String> {
    let bindings = profile["skillPackageBindings"].as_array();
    Ok(packages(workspace)?
        .into_iter()
        .filter(|skill| {
            skill.enabled
                && bindings.is_some_and(|bindings| {
                    bindings.iter().any(|binding| {
                        binding["skillId"] == skill.id && binding["version"] == skill.version
                    })
                })
        })
        .collect())
}

fn storage() -> PathBuf {
    crate::harness_config::global_dir().join("skill-packages")
}

fn managed_root(storage: &Path, skill: &ManagedSkill) -> Result<PathBuf, String> {
    if !hex(&skill.bundle, 32) || !slug(&skill.name) {
        return Err("目录技能路径无效".into());
    }
    let store = storage.canonicalize().map_err(|_| "目录技能存储不可用")?;
    if checked(&store, storage).as_ref() != Some(&store) {
        return Err("目录技能存储路径包含链接".into());
    }
    let path = store.join(&skill.bundle).join(&skill.name);
    checked(&store, &path)
        .filter(|root| root == &path && root.is_dir())
        .ok_or_else(|| "目录技能文件缺失或路径已变化".into())
}

fn join_relative(root: &Path, path: &str) -> PathBuf {
    let mut joined = root.to_path_buf();
    joined.extend(path.split('/'));
    joined
}

fn package_file_at(storage: &Path, skill: &ManagedSkill, path: &str) -> Result<Vec<u8>, String> {
    let expected = skill
        .files
        .get(path)
        .filter(|_| relative(path))
        .ok_or("文件不在已安装的目录技能中")?;
    let root = managed_root(storage, skill)?;
    let bytes = read_source(&root, &join_relative(&root, path), FILE_LIMIT)?;
    if digest(&bytes) != *expected {
        return Err("目录技能文件已变化，请重新导入并复核绑定版本".into());
    }
    Ok(bytes)
}

pub(crate) fn package_file(skill: &ManagedSkill, path: &str) -> Result<Vec<u8>, String> {
    package_file_at(&storage(), skill, path)
}

pub(crate) fn entry_document(skill: &ManagedSkill) -> Result<String, String> {
    let raw = String::from_utf8(package_file(skill, "SKILL.md")?)
        .map_err(|_| "SKILL.md 必须使用 UTF-8")?;
    Ok(split_entry(&raw)?.1.to_owned())
}

fn reference_text(store: &Path, skill: &ManagedSkill, path: &str) -> Result<String, String> {
    let lower = path.to_ascii_lowercase();
    if !(path.starts_with("references/") || path.starts_with("agents/"))
        || ![
            ".md",
            ".markdown",
            ".txt",
            ".rst",
            ".json",
            ".yaml",
            ".yml",
            ".csv",
        ]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
    {
        return Err("只允许读取已登记的技能参考资料".into());
    }
    let bytes = package_file_at(store, skill, path)?;
    if bytes.len() > REFERENCE_LIMIT || bytes.contains(&0) {
        return Err("参考资料必须是 64 KiB 内的 UTF-8 文本".into());
    }
    String::from_utf8(bytes).map_err(|_| "参考资料必须使用 UTF-8".into())
}

pub(crate) fn read_reference(
    skills: &[ManagedSkill],
    id: &str,
    path: &str,
) -> Result<String, String> {
    read_reference_at(&storage(), skills, id, path)
}

fn read_reference_at(
    store: &Path,
    skills: &[ManagedSkill],
    id: &str,
    path: &str,
) -> Result<String, String> {
    let skill = skills
        .iter()
        .find(|skill| skill.id == id && skill.enabled)
        .ok_or("本方案未绑定此技能版本")?;
    if path == "SKILL.md" {
        let raw = String::from_utf8(package_file_at(store, skill, path)?)
            .map_err(|_| "SKILL.md 必须使用 UTF-8")?;
        return Ok(split_entry(&raw)?.1.to_owned());
    }
    let candidate = path.strip_prefix("../").unwrap_or(path);
    if let Some((name, rest)) = candidate.split_once('/') {
        if skill
            .dependencies
            .iter()
            .any(|dependency| dependency == name)
        {
            let other = skills
                .iter()
                .find(|other| other.name == name && other.enabled)
                .ok_or("本方案未绑定跨引用的技能版本")?;
            return reference_text(store, other, rest);
        }
    }
    reference_text(store, skill, path)
}

pub(crate) fn script_path(skill: &ManagedSkill, entry: &ScriptEntry) -> Result<PathBuf, String> {
    if !skill.entries.contains(entry)
        || !entry.script_path.starts_with("scripts/")
        || !entry.script_path.ends_with(".py")
    {
        return Err("技能脚本入口不存在或类型无效".into());
    }
    package_file(skill, &entry.script_path)?;
    Ok(join_relative(
        &managed_root(&storage(), skill)?,
        &entry.script_path,
    ))
}

pub(crate) fn read_for_center(skill: &ManagedSkill, path: &str) -> Result<String, String> {
    if path == "SKILL.md" {
        return entry_document(skill);
    }
    reference_text(&storage(), skill, path)
}

fn summary(skill: &ManagedSkill) -> Value {
    let root = managed_root(&storage(), skill).ok();
    let missing = root.as_ref().is_none_or(|root| {
        skill.files.keys().any(|file| {
            let path = join_relative(root, file);
            checked(root, &path).as_ref() != Some(&path) || !path.is_file()
        })
    });
    json!({"id":skill.id,"name":skill.name,"description":skill.description,
        "version":skill.version,"enabled":skill.enabled,"files":skill.files.keys().collect::<Vec<_>>(),
        "dependencies":skill.dependencies,"entries":skill.entries,"missing":missing})
}

pub(crate) fn summarize(workspace: &Value) -> Result<Vec<Value>, String> {
    Ok(packages(workspace)?.iter().map(summary).collect())
}

impl Import {
    pub(crate) fn preview(&self, workspace: &Value) -> Result<Value, String> {
        let packages = packages(workspace)?;
        let skills = self.skills.iter().map(|skill| {
            let version_input = skill.files.iter().map(|(path, file)| (path, &file.hash)).collect::<Vec<_>>();
            let version = digest(&serde_json::to_vec(&version_input).expect("hashes are strings"));
            let mut row = json!({"name":skill.name,"description":skill.description,"version":version,
                "files":skill.files.keys().collect::<Vec<_>>(),"dependencies":skill.dependencies});
            if let Some(conflict) = packages.iter().find(|entry| entry.name == skill.name) {
                row["conflict"] = json!({"id":conflict.id,"version":conflict.version});
            }
            row
        }).collect::<Vec<_>>();
        Ok(
            json!({"sourcePath":self.source_path,"fingerprint":self.fingerprint,
            "manifestVerified":self.manifest_verified,"skills":skills}),
        )
    }
}

fn stage_bundle(store: &Path, import: &Import, bundle: &str) -> Result<PathBuf, String> {
    fs::create_dir_all(store).map_err(|_| "无法创建目录技能存储")?;
    let canonical = store.canonicalize().map_err(|_| "无法定位目录技能存储")?;
    if checked(&canonical, store).as_ref() != Some(&canonical) {
        return Err("目录技能存储路径包含链接".into());
    }
    let path = canonical.join(bundle);
    fs::create_dir(&path).map_err(|_| "无法创建目录技能版本")?;
    let result = (|| -> Result<(), String> {
        for skill in &import.skills {
            let root = path.join(&skill.name);
            fs::create_dir(&root).map_err(|_| "无法创建托管技能目录")?;
            for (name, source) in &skill.files {
                let file = join_relative(&root, name);
                let parent = file.parent().ok_or("技能文件路径无效")?;
                fs::create_dir_all(parent).map_err(|_| "无法创建托管技能子目录")?;
                if checked(&path, parent).as_deref() != Some(parent) {
                    return Err("技能版本存储含链接".into());
                }
                let mut handle = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&file)
                    .map_err(|_| "无法写入托管技能文件")?;
                if !handle_inside(&handle, &path, &file) {
                    return Err("无法确认托管技能文件路径".into());
                }
                handle
                    .write_all(&source.bytes)
                    .and_then(|_| handle.sync_all())
                    .map_err(|_| "托管技能文件写入失败")?;
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        drop_bundle(&path);
        return Err(error);
    }
    Ok(path)
}

fn drop_bundle(path: &Path) {
    // Cleanup is limited to a generated directory under the managed store.
    if let Some(parent) = path.parent() {
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| hex(name, 32))
            && parent
                .file_name()
                .is_some_and(|name| name == "skill-packages")
            && checked(parent, path).as_deref() == Some(path)
        {
            let _ = fs::remove_dir_all(path);
        }
    }
}

fn affected_profiles(workspace: &Value, ids: &BTreeSet<String>) -> Vec<String> {
    workspace["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|profile| {
            profile["skillPackageBindings"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|binding| {
                    binding["skillId"]
                        .as_str()
                        .is_some_and(|id| ids.contains(id))
                })
        })
        .filter_map(|profile| profile["id"].as_str().map(str::to_owned))
        .collect()
}

pub(crate) fn install(
    conn: &mut rusqlite::Connection,
    request: &InstallRequest,
    import: Import,
) -> Result<Vec<String>, String> {
    install_at(conn, request, import, &storage())
}

fn install_at(
    conn: &mut rusqlite::Connection,
    request: &InstallRequest,
    import: Import,
    store: &Path,
) -> Result<Vec<String>, String> {
    if request.expected_fingerprint != import.fingerprint {
        return Err("技能来源在预览后发生变化，请重新预览".into());
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let mut workspace = require_revision(&tx, request.expected_revision)?;
    let previous = packages(&workspace)?;
    let replace_ids: BTreeSet<_> = request.replace_ids.iter().cloned().collect();
    let conflicts: BTreeSet<_> = previous
        .iter()
        .filter(|entry| import.skills.iter().any(|skill| skill.name == entry.name))
        .map(|entry| entry.id.clone())
        .collect();
    if request.replace_ids.len() != replace_ids.len() || replace_ids != conflicts {
        return Err("同名目录技能须显式确认替换，请重新预览".into());
    }
    if previous.len() + import.skills.len() - conflicts.len() > CATALOG_LIMIT {
        return Err("已安装的目录技能数超过上限".into());
    }
    let bundle = random_id();
    let mut all: Vec<_> = previous
        .iter()
        .filter(|entry| !conflicts.contains(&entry.id))
        .cloned()
        .collect();
    let affected = affected_profiles(&workspace, &conflicts);
    for skill in &import.skills {
        let old = previous.iter().find(|entry| entry.name == skill.name);
        all.push(ManagedSkill {
            id: old
                .map(|entry| entry.id.clone())
                .unwrap_or_else(|| format!("package-{}", random_id())),
            name: skill.name.clone(),
            description: skill.description.clone(),
            version: random_id(),
            enabled: old.is_none_or(|entry| entry.enabled),
            dependencies: skill.dependencies.iter().cloned().collect(),
            entries: Vec::new(),
            files: skill
                .files
                .iter()
                .map(|(name, file)| (name.clone(), file.hash.clone()))
                .collect(),
            bundle: bundle.clone(),
        });
    }
    all.sort_by(|a, b| a.name.cmp(&b.name));
    workspace["skillPackages"] = serde_json::to_value(&all).map_err(|e| e.to_string())?;
    let staged = stage_bundle(store, &import, &bundle)?;
    let saved = crate::im_workspace::save_in_transaction(&tx, workspace)
        .and_then(|_| tx.commit().map_err(|e| e.to_string()));
    if let Err(error) = saved {
        drop_bundle(&staged);
        return Err(error);
    }
    drop_unreferenced(store, &previous, &all);
    Ok(affected)
}

fn require_revision(conn: &rusqlite::Connection, expected_revision: u64) -> Result<Value, String> {
    let workspace =
        crate::im_workspace::load(conn)?.ok_or("IM_WORKSPACE_MISSING: 请先初始化原配置")?;
    if workspace["revision"].as_u64() != Some(expected_revision) {
        return Err("IM_WORKSPACE_CONFLICT: 能力资源已变更，请刷新后再保存".into());
    }
    Ok(workspace)
}

fn drop_unreferenced(store: &Path, previous: &[ManagedSkill], current: &[ManagedSkill]) {
    let Ok(canonical) = store.canonicalize() else {
        return;
    };
    if checked(&canonical, store).as_ref() != Some(&canonical) {
        return;
    }
    let keep: BTreeSet<_> = current.iter().map(|entry| &entry.bundle).collect();
    let removed: BTreeSet<_> = previous
        .iter()
        .map(|entry| &entry.bundle)
        .filter(|bundle| !keep.contains(bundle))
        .collect();
    for old in removed {
        drop_bundle(&canonical.join(old));
    }
}

fn validate_python(path: &str) -> Result<(), String> {
    let path = Path::new(path);
    if !path.is_absolute()
        || !safe_components(path)
        || !path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.eq_ignore_ascii_case("python.exe") || name.eq_ignore_ascii_case("python3.exe")
            })
    {
        return Err("请指定已安装的 Python 解释器绝对路径（python.exe 或 python3.exe）".into());
    }
    let root = path
        .parent()
        .and_then(|parent| parent.canonicalize().ok())
        .ok_or("Python 解释器路径不存在")?;
    if checked(&root, path).is_none_or(|exe| !exe.is_file()) {
        return Err("Python 解释器缺失或包含链接".into());
    }
    Ok(())
}

fn argument_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn validate_entries(
    store: &Path,
    skill: &ManagedSkill,
    entries: &[ScriptEntry],
    workspace: &Value,
) -> Result<(), String> {
    if entries.len() > 32 {
        return Err("每个技能最多登记 32 个脚本入口".into());
    }
    let mut ids = BTreeSet::new();
    for entry in entries {
        if !argument_name(&entry.id)
            || !ids.insert(&entry.id)
            || entry.label.trim().is_empty()
            || entry.label.chars().count() > 120
            || entry.label.chars().any(char::is_control)
            || !entry.script_path.starts_with("scripts/")
            || !entry.script_path.ends_with(".py")
            || !skill.files.contains_key(&entry.script_path)
            || entry.fixed_args.len() > 32
            || entry
                .fixed_args
                .iter()
                .any(|arg| arg.len() > 1000 || arg.chars().any(char::is_control))
            || entry.parameters.len() > 24
            || entry.connector_ids.len() > 16
        {
            return Err("脚本入口名称、路径、固定参数或长度无效".into());
        }
        validate_python(&entry.python_path)?;
        package_file_at(store, skill, &entry.script_path)?;
        let mut parameter_names = BTreeSet::new();
        for parameter in &entry.parameters {
            if !argument_name(&parameter.name)
                || !parameter_names.insert(&parameter.name)
                || !matches!(
                    parameter.kind.as_str(),
                    "text" | "integer" | "boolean" | "inputFile" | "outputFile"
                )
            {
                return Err("脚本参数名称或类型无效".into());
            }
        }
        let mut connectors = BTreeSet::new();
        for id in &entry.connector_ids {
            if !connectors.insert(id)
                || !workspace["connectors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|connector| connector["id"] == *id)
            {
                return Err("脚本入口引用了重复或不存在的连接器".into());
            }
        }
    }
    Ok(())
}

pub(crate) fn update(
    conn: &mut rusqlite::Connection,
    request: &UpdateRequest,
) -> Result<Vec<String>, String> {
    update_at(conn, request, &storage())
}

fn update_at(
    conn: &mut rusqlite::Connection,
    request: &UpdateRequest,
    store: &Path,
) -> Result<Vec<String>, String> {
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let mut workspace = require_revision(&tx, request.expected_revision)?;
    let previous = packages(&workspace)?;
    let mut all = previous.clone();
    let index = all
        .iter()
        .position(|entry| entry.id == request.id && entry.version == request.version)
        .ok_or("目录技能缺失或版本已变更，请刷新")?;
    let affected = affected_profiles(&workspace, &BTreeSet::from([request.id.clone()]));
    if request.remove {
        if !affected.is_empty() && !request.detach {
            return Err("目录技能仍在使用，请确认解除绑定后删除".into());
        }
        for profile in workspace["profiles"]
            .as_array_mut()
            .ok_or("能力方案配置损坏")?
        {
            // Older profiles may omit skillPackageBindings entirely. Using
            // IndexMut here would insert a null field and make validation fail
            // with "目录技能绑定必须是数组" while deleting an unused package.
            match profile.get_mut("skillPackageBindings") {
                Some(Value::Array(bindings)) => {
                    bindings.retain(|binding| binding["skillId"] != request.id);
                }
                Some(Value::Null) => {
                    profile
                        .as_object_mut()
                        .expect("profile must be an object")
                        .remove("skillPackageBindings");
                }
                _ => {}
            }
        }
        all.remove(index);
    } else {
        let entry = &mut all[index];
        if let Some(entries) = &request.entries {
            if entries != &entry.entries {
                validate_entries(store, entry, entries, &workspace)?;
                entry.entries = entries.clone();
                entry.version = random_id();
            }
        }
        if let Some(enabled) = request.enabled {
            entry.enabled = enabled;
        }
    }
    workspace["skillPackages"] = serde_json::to_value(&all).map_err(|e| e.to_string())?;
    crate::im_workspace::save_in_transaction(&tx, workspace)?;
    tx.commit().map_err(|e| e.to_string())?;
    drop_unreferenced(store, &previous, &all);
    Ok(affected)
}

pub(crate) fn check(skill: &ManagedSkill, workspace: &Value) -> Result<String, String> {
    for path in skill.files.keys() {
        package_file(skill, path)?;
    }
    validate_entries(&storage(), skill, &skill.entries, workspace)?;
    let available = packages(workspace)?;
    for dependency in &skill.dependencies {
        if !available.iter().any(|entry| {
            entry.name == *dependency && entry.enabled && entry_document(entry).is_ok()
        }) {
            return Err(format!("目录技能依赖缺失或已停用：{dependency}"));
        }
    }
    Ok("已核对托管文件、依赖和脚本入口，检查过程未执行脚本".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("workbench-skill-test-{}", random_id()));
            fs::create_dir(&directory).unwrap();
            Self(directory.canonicalize().unwrap())
        }

        fn file(&self, name: &str, contents: &str) {
            let path = join_relative(&self.0, name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }

        fn skill(&self, name: &str, body: &str) {
            self.file(
                &format!("skills/{name}/SKILL.md"),
                &format!("---\nname: {name}\ndescription: Local test skill\n---\n{body}\n"),
            );
        }

        fn import(&self, selection: &str) -> Result<Import, String> {
            let source = if selection.is_empty() {
                self.0.clone()
            } else {
                join_relative(&self.0, selection)
            };
            scan(source.to_str().unwrap())
        }

        fn store(&self) -> PathBuf {
            self.0.join("skill-packages")
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            if self
                .0
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("workbench-skill-test-"))
            {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
    }

    fn manifest(import: &Import, prefix: &str) -> String {
        import
            .skills
            .iter()
            .flat_map(|skill| {
                skill.files.iter().map(move |(path, file)| {
                    format!("{}  {prefix}{}/{path}\r\n", file.hash, skill.name)
                })
            })
            .collect()
    }

    fn database() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        crate::im_workspace::init(&db).unwrap();
        crate::im_workspace::save(&mut db, json!({"schemaVersion":1,"revision":0,"accounts":[],
            "profiles":[{"id":"profile","revision":1,"config":{"permission":"read"},
            "skillNames":["legacy"],"mcpServerIds":[],"connectorIds":[]}],"connectors":[],"skills":[]})).unwrap();
        db
    }

    fn workspace(db: &Connection) -> Value {
        crate::im_workspace::load(db).unwrap().unwrap()
    }

    fn request(db: &Connection, import: &Import) -> InstallRequest {
        InstallRequest {
            source_path: import.source_path.clone(),
            expected_fingerprint: import.fingerprint.clone(),
            expected_revision: workspace(db)["revision"].as_u64().unwrap(),
            replace_ids: vec![],
            workspace_path: None,
        }
    }

    fn bind(db: &mut Connection, skills: &[ManagedSkill]) {
        let mut snapshot = workspace(db);
        snapshot["profiles"][0]["skillPackageBindings"] = json!(skills
            .iter()
            .map(|skill| { json!({"skillId":skill.id,"version":skill.version,"entryIds":[]}) })
            .collect::<Vec<_>>());
        crate::im_workspace::save(db, snapshot).unwrap();
    }

    #[test]
    fn reads_all_selection_forms_and_verifies_manifest() {
        let fixture = Fixture::new();
        fixture.skill("one", "Read `two/references/audit.md`.");
        fixture.skill("two", "Inspect the reference.");
        fixture.file("skills/two/references/audit.md", "Audit contents");
        fixture.file("skills/two/agents/openai.yaml", "name: Local fixture");
        fixture.file(
            "skills/two/scripts/query.py",
            "raise RuntimeError('Never launched by import')",
        );
        let first = fixture.import("").unwrap();
        assert!(!first.manifest_verified);
        fixture.file("SHA256SUMS", &manifest(&first, "skills/"));
        let root = fixture.import("").unwrap();
        let folder = fixture.import("skills").unwrap();
        let single = fixture.import("skills/two").unwrap();
        assert!(root.manifest_verified && folder.manifest_verified && single.manifest_verified);
        assert_eq!(root.fingerprint, folder.fingerprint);
        assert_eq!(
            root.skills[0].dependencies,
            BTreeSet::from(["two".to_owned()])
        );
        assert_eq!(single.skills[0].files.len(), 4);
        fixture.file("skills/two/references/audit.md", "Changed");
        assert!(fixture.import("").err().unwrap().contains("SHA256SUMS"));
    }

    #[test]
    fn rejects_manifest_paths_and_hard_links() {
        let fixture = Fixture::new();
        fixture.skill("one", "Local contents.");
        let imported = fixture.import("").unwrap();
        fixture.file(
            "SHA256SUMS",
            &format!(
                "{}{}  ../outside.md\n",
                manifest(&imported, "skills/"),
                "a".repeat(64)
            ),
        );
        assert!(fixture.import("").err().unwrap().contains("SHA256SUMS"));
        fs::remove_file(fixture.0.join("SHA256SUMS")).unwrap();
        fs::hard_link(
            join_relative(&fixture.0, "skills/one/SKILL.md"),
            join_relative(&fixture.0, "skills/one/copy.md"),
        )
        .unwrap();
        assert!(fixture.import("").err().unwrap().contains("链接"));
        for path in [
            "../outside",
            "/rooted",
            "a/../b",
            "references/NUL.txt",
            "references/com1.txt",
            "references/a:stream",
        ] {
            assert!(!relative(path), "accepted {path}");
        }
    }

    #[test]
    fn installed_files_and_cross_skill_references_need_current_bindings() {
        let fixture = Fixture::new();
        fixture.skill("one", "Read `two/references/audit.md`.");
        fixture.skill("two", "Read audit.");
        fixture.file("skills/two/references/audit.md", "Audit contents");
        fixture.file(
            "skills/two/scripts/query.py",
            "raise RuntimeError('Never launched by import')",
        );
        let mut db = database();
        let imported = fixture.import("").unwrap();
        install_at(
            &mut db,
            &request(&database(), &imported),
            imported,
            &fixture.store(),
        )
        .unwrap();
        let installed = packages(&workspace(&db)).unwrap();
        let (one, two) = (&installed[0], &installed[1]);
        let target = "../two/references/audit.md";
        assert!(read_reference_at(&fixture.store(), &[], &one.id, target).is_err());
        assert!(
            read_reference_at(&fixture.store(), std::slice::from_ref(one), &one.id, target)
                .is_err()
        );
        bind(&mut db, &installed);
        let snapshot = workspace(&db);
        let bound = bound_packages(&snapshot, &snapshot["profiles"][0]).unwrap();
        assert_eq!(
            read_reference_at(&fixture.store(), &bound, &one.id, target).unwrap(),
            "Audit contents"
        );
        assert!(read_reference_at(&fixture.store(), &bound, &two.id, "scripts/query.py").is_err());
        let copy = join_relative(
            &managed_root(&fixture.store(), two).unwrap(),
            "references/audit.md",
        );
        fs::write(copy, "Edited managed copy").unwrap();
        assert!(read_reference_at(&fixture.store(), &bound, &one.id, target).is_err());
    }

    #[test]
    fn install_is_pinned_to_preview_and_replacement_requires_confirmation() {
        let fixture = Fixture::new();
        fixture.skill("one", "First contents.");
        let mut db = database();
        let initial = fixture.import("").unwrap();
        let initial_request = request(&db, &initial);
        fixture.skill("one", "Second contents.");
        assert!(install_at(
            &mut db,
            &initial_request,
            fixture.import("").unwrap(),
            &fixture.store()
        )
        .is_err());
        let second = fixture.import("").unwrap();
        let second_request = request(&db, &second);
        install_at(&mut db, &second_request, second, &fixture.store()).unwrap();
        let initial_packages = packages(&workspace(&db)).unwrap();
        bind(&mut db, &initial_packages);
        let old = &initial_packages[0];
        let mut replace = request(&db, &fixture.import("").unwrap());
        assert_eq!(
            fixture
                .import("")
                .unwrap()
                .preview(&workspace(&db))
                .unwrap()["skills"][0]["conflict"]["id"],
            old.id
        );
        assert!(install_at(
            &mut db,
            &replace,
            fixture.import("").unwrap(),
            &fixture.store()
        )
        .is_err());
        replace.replace_ids = vec![old.id.clone()];
        assert_eq!(
            install_at(
                &mut db,
                &replace,
                fixture.import("").unwrap(),
                &fixture.store()
            )
            .unwrap(),
            ["profile"]
        );
        let snapshot = workspace(&db);
        let current = packages(&snapshot).unwrap().remove(0);
        assert_eq!(old.id, current.id);
        assert_ne!(old.version, current.version);
        assert!(!fixture.store().join(&old.bundle).exists());
        assert!(bound_packages(&snapshot, &snapshot["profiles"][0])
            .unwrap()
            .is_empty());
        assert_eq!(snapshot["profiles"][0]["skillNames"], json!(["legacy"]));
    }

    #[test]
    fn script_registration_rotates_version_and_remove_detaches() {
        let fixture = Fixture::new();
        fixture.skill("one", "Local contents.");
        fixture.file(
            "skills/one/scripts/local.py",
            "raise RuntimeError('Never launched by registration')",
        );
        fixture.file(
            "runtime/python.exe",
            "fixture interpreter path; not executable",
        );
        let mut db = database();
        let import = fixture.import("").unwrap();
        let install = request(&db, &import);
        install_at(&mut db, &install, import, &fixture.store()).unwrap();
        let installed = packages(&workspace(&db)).unwrap();
        bind(&mut db, &installed);
        let old = &installed[0];
        let entry = ScriptEntry {
            id: "run-local".into(),
            label: "Run local".into(),
            script_path: "scripts/local.py".into(),
            python_path: join_relative(&fixture.0, "runtime/python.exe")
                .to_str()
                .unwrap()
                .into(),
            fixed_args: vec![],
            parameters: vec![ScriptParameter {
                name: "sample".into(),
                kind: "inputFile".into(),
                required: true,
            }],
            connector_ids: vec![],
        };
        let mut update = UpdateRequest {
            id: old.id.clone(),
            version: old.version.clone(),
            expected_revision: workspace(&db)["revision"].as_u64().unwrap(),
            enabled: None,
            entries: Some(vec![entry]),
            remove: false,
            detach: false,
            workspace_path: None,
        };
        update_at(&mut db, &update, &fixture.store()).unwrap();
        let snapshot = workspace(&db);
        let edited = packages(&snapshot).unwrap().remove(0);
        assert_ne!(edited.version, old.version);
        assert!(bound_packages(&snapshot, &snapshot["profiles"][0])
            .unwrap()
            .is_empty());
        bind(&mut db, &[edited.clone()]);
        update.version = edited.version;
        update.expected_revision = workspace(&db)["revision"].as_u64().unwrap();
        update.entries = None;
        update.enabled = Some(false);
        update_at(&mut db, &update, &fixture.store()).unwrap();
        let disabled = workspace(&db);
        assert!(bound_packages(&disabled, &disabled["profiles"][0])
            .unwrap()
            .is_empty());
        update.expected_revision = disabled["revision"].as_u64().unwrap();
        update.enabled = None;
        update.remove = true;
        assert!(update_at(&mut db, &update, &fixture.store()).is_err());
        update.detach = true;
        update_at(&mut db, &update, &fixture.store()).unwrap();
        let deleted = workspace(&db);
        assert_eq!(deleted["profiles"][0]["skillPackageBindings"], json!([]));
        assert!(packages(&deleted).unwrap().is_empty());
        assert!(!fixture.store().join(edited.bundle).exists());
    }

    #[test]
    fn remove_unbound_package_preserves_profiles_without_package_bindings() {
        let fixture = Fixture::new();
        fixture.skill("one", "Local contents.");
        let mut db = database();
        let import = fixture.import("").unwrap();
        let install = request(&db, &import);
        install_at(&mut db, &install, import, &fixture.store()).unwrap();
        let installed = packages(&workspace(&db)).unwrap().remove(0);
        assert!(workspace(&db)["profiles"][0].get("skillPackageBindings").is_none());

        let remove = UpdateRequest {
            id: installed.id,
            version: installed.version,
            expected_revision: workspace(&db)["revision"].as_u64().unwrap(),
            enabled: None,
            entries: None,
            remove: true,
            detach: false,
            workspace_path: None,
        };
        update_at(&mut db, &remove, &fixture.store()).unwrap();
        let deleted = workspace(&db);
        assert!(deleted["profiles"][0].get("skillPackageBindings").is_none());
        assert!(packages(&deleted).unwrap().is_empty());
    }

    #[test]
    #[ignore = "requires externally supplied B1 handoff directory"]
    fn validates_supplied_handoff() {
        let root =
            std::env::var("WORKBENCH_B1_HANDOFF_FIXTURE").expect("set external handoff directory");
        let root_import = scan(&root).unwrap();
        let root = Path::new(&root);
        let from_skills = scan(root.join("skills").to_str().unwrap()).unwrap();
        assert!(root_import.manifest_verified && from_skills.manifest_verified);
        assert_eq!(root_import.fingerprint, from_skills.fingerprint);
        let counts: Vec<_> = root_import
            .skills
            .iter()
            .map(|skill| (skill.name.as_str(), skill.files.len()))
            .collect();
        assert_eq!(
            counts,
            [
                ("pmys-skywalking-logs", 3),
                ("steel-b1-e2e-test", 7),
                ("steel-b1-prod-compensation", 5)
            ]
        );
        let single = scan(
            join_relative(root, "skills/steel-b1-prod-compensation")
                .to_str()
                .unwrap(),
        )
        .unwrap();
        assert!(single.manifest_verified);
        assert_eq!(
            single.skills[0].dependencies,
            BTreeSet::from([
                "pmys-skywalking-logs".to_owned(),
                "steel-b1-e2e-test".to_owned()
            ])
        );
        assert_eq!(
            single.skills[0].dependencies,
            root_import.skills[2].dependencies
        );

        let target = Fixture::new();
        let mut db = database();
        let initial_request = request(&db, &root_import);
        assert!(
            install_at(&mut db, &initial_request, root_import, &target.store())
                .unwrap()
                .is_empty()
        );
        let installed = packages(&workspace(&db)).unwrap();
        assert_eq!(
            installed
                .iter()
                .map(|skill| skill.files.len())
                .sum::<usize>(),
            15
        );
        let compensation = &installed[2];
        let mut snapshot = workspace(&db);
        snapshot["connectors"] = json!([
            {"id":"log-a","kind":"skywalking","config":{"env":"test"}},
            {"id":"log-b","kind":"skywalking","config":{"env":"test"}},
            {"id":"test-a","kind":"b1-test","config":{}},
            {"id":"test-b","kind":"b1-test","config":{}},
            {"id":"prod","kind":"b1-production","config":{"sendEnabled":false}}
        ]);
        let ids = json!(["log-a", "log-b", "test-a", "test-b", "prod"]);
        snapshot["profiles"][0]["connectorIds"] = ids.clone();
        crate::im_workspace::save(&mut db, snapshot).unwrap();
        bind(&mut db, &installed);
        let snapshot = workspace(&db);
        assert_eq!(snapshot["profiles"][0]["connectorIds"], ids);
        let bound = bound_packages(&snapshot, &snapshot["profiles"][0]).unwrap();
        let reference = "../steel-b1-e2e-test/references/audit.md";
        assert!(read_reference_at(&target.store(), &bound, &compensation.id, reference).is_ok());
        assert!(read_reference_at(
            &target.store(),
            &bound,
            &compensation.id,
            "agents/openai.yaml"
        )
        .is_ok());

        let mut replace = request(&db, &from_skills);
        assert!(install_at(
            &mut db,
            &replace,
            scan(root.to_str().unwrap()).unwrap(),
            &target.store()
        )
        .is_err());
        replace.replace_ids = installed.iter().map(|skill| skill.id.clone()).collect();
        assert_eq!(
            install_at(&mut db, &replace, from_skills, &target.store()).unwrap(),
            ["profile"]
        );
        let snapshot = workspace(&db);
        assert!(bound_packages(&snapshot, &snapshot["profiles"][0])
            .unwrap()
            .is_empty());
        assert_eq!(snapshot["profiles"][0]["connectorIds"], ids);
    }
}
