//! Offline Windows Python runner. AppContainer gets a fresh SID and no capabilities.
use crate::skill_packages::{self, ManagedSkill, ScriptEntry};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

const INPUT_LIMIT: usize = 8 * 1024 * 1024;
const OUTPUT_LIMIT: usize = 48 * 1024;
const TOTAL_INPUT_LIMIT: usize = 24 * 1024 * 1024;

fn resolve_input(repo: &str, path: &str) -> Result<(PathBuf, PathBuf), String> {
    let relative = Path::new(path);
    if path.trim().is_empty()
        || relative.is_absolute()
        || !crate::im_codex_files::safe_components(relative)
        || !relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err("输入文件须是授权工作区内的普通相对路径".into());
    }
    let root = crate::agent_fs::repo_root(repo)?;
    let joined = root.join(relative);
    let safe = crate::wecom_source_hints::checked(&root, &joined).ok_or("输入文件超出授权范围")?;
    if !crate::im_codex_files::safe_existing_file(&root, &safe) {
        return Err("输入文件不可用或超出授权范围".into());
    }
    Ok((root, safe))
}

pub(crate) fn validate_arguments(
    entry: &ScriptEntry,
    args: &Value,
    repo: &str,
) -> Result<(), String> {
    let args = args.as_object().ok_or("入口参数须是对象")?;
    if args
        .keys()
        .any(|key| !entry.parameters.iter().any(|p| p.name == *key))
    {
        return Err("包含未登记的入口参数".into());
    }
    for parameter in &entry.parameters {
        let Some(value) = args.get(&parameter.name) else {
            if parameter.required {
                return Err(format!("缺少参数 {}", parameter.name));
            }
            continue;
        };
        let valid = match parameter.kind.as_str() {
            "text" => value
                .as_str()
                .is_some_and(|v| v.len() <= 2048 && !v.chars().any(char::is_control)),
            "integer" => value.as_i64().is_some(),
            "boolean" => value.is_boolean(),
            "inputFile" => value
                .as_str()
                .is_some_and(|v| v.len() <= 512 && resolve_input(repo, v).is_ok()),
            "outputFile" => value.as_bool() == Some(true),
            _ => false,
        };
        if !valid {
            return Err(format!("参数 {} 类型、范围或文件路径无效", parameter.name));
        }
    }
    Ok(())
}

struct WorkDir(PathBuf);
impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workdir() -> Result<WorkDir, String> {
    let base = fs::canonicalize(std::env::temp_dir()).map_err(|_| "系统临时目录不可用")?;
    let dir = base.join(format!("awb-skill-{:032x}", rand::random::<u128>()));
    fs::create_dir(&dir).map_err(|_| "无法创建技能临时目录")?;
    Ok(WorkDir(dir))
}

fn stage_packages(
    root: &Path,
    packages: &[ManagedSkill],
    selected: &ManagedSkill,
    live: &impl Fn() -> bool,
) -> Result<(), String> {
    let mut pending = vec![selected];
    let mut seen = std::collections::HashSet::new();
    let mut remaining: usize = 48 * 1024 * 1024;
    while let Some(skill) = pending.pop() {
        if !seen.insert(&skill.id) {
            continue;
        }
        for dependency in &skill.dependencies {
            pending.push(
                packages
                    .iter()
                    .find(|other| &other.name == dependency)
                    .ok_or("方案缺少脚本所需的同级技能绑定")?,
            );
        }
        for relative in skill.files.keys() {
            if !live() {
                return Err("本轮技能授权已结束".into());
            }
            let bytes = skill_packages::package_file(skill, relative)?;
            remaining = remaining
                .checked_sub(bytes.len())
                .ok_or("脚本及依赖超过暂存上限")?;
            let target = root.join(&skill.name).join(relative);
            fs::create_dir_all(target.parent().ok_or("技能路径无效")?)
                .map_err(|_| "技能目录暂存失败")?;
            fs::write(target, bytes).map_err(|_| "技能文件暂存失败")?;
        }
    }
    Ok(())
}

fn io_args(
    root: &Path,
    entry: &ScriptEntry,
    args: &Value,
    repo: &str,
) -> Result<(Vec<String>, Vec<(String, PathBuf)>), String> {
    let mut argv = entry.fixed_args.clone();
    let mut outputs = Vec::new();
    let mut remaining = TOTAL_INPUT_LIMIT;
    for (index, parameter) in entry.parameters.iter().enumerate() {
        let Some(value) = args.get(&parameter.name) else {
            continue;
        };
        let flag = format!("--{}", parameter.name);
        match parameter.kind.as_str() {
            "inputFile" => {
                let (allowed, input) = resolve_input(repo, value.as_str().unwrap_or_default())?;
                let bytes = crate::im_codex_files::safe_file_bytes(
                    &allowed,
                    &input,
                    INPUT_LIMIT.min(remaining),
                )
                .ok_or("输入文件不可读或超过限额")?;
                remaining -= bytes.len();
                let extension = input
                    .extension()
                    .and_then(|e| e.to_str())
                    .filter(|e| e.len() <= 12 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
                    .unwrap_or("bin");
                let staged = root.join("input").join(format!("{index}.{extension}"));
                fs::write(&staged, bytes).map_err(|_| "输入文件暂存失败")?;
                argv.push(format!("{flag}={}", staged.display()));
            }
            "outputFile" => {
                let staged = root.join("output").join(format!("{index}.txt"));
                fs::File::create_new(&staged).map_err(|_| "输出文件初始化失败")?;
                argv.push(format!("{flag}={}", staged.display()));
                outputs.push((parameter.name.clone(), staged));
            }
            _ => argv.push(format!(
                "{flag}={}",
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string())
            )),
        }
    }
    Ok((argv, outputs))
}

pub(crate) fn run(
    packages: &[ManagedSkill],
    id: &str,
    entry: &ScriptEntry,
    args: &Value,
    repo: &str,
    live: impl Fn() -> bool,
) -> Result<String, String> {
    if !live() {
        return Err("本轮技能授权已结束".into());
    }
    let skill = packages
        .iter()
        .find(|pkg| pkg.id == id)
        .ok_or("未绑定技能")?;
    skill_packages::script_path(skill, entry)?;
    validate_arguments(entry, args, repo)?;
    let dir = workdir()?;
    for name in ["python", "packages", "input", "output", "temp"] {
        fs::create_dir(dir.0.join(name)).map_err(|_| "技能暂存目录创建失败")?;
    }
    let packages_root = dir.0.join("packages");
    stage_packages(&packages_root, packages, skill, &live)?;
    let script = packages_root.join(&skill.name).join(&entry.script_path);
    let python = platform::stage_python(&entry.python_path, &dir.0.join("python"), &live)?;
    let (argv, outputs) = io_args(&dir.0, entry, args, repo)?;
    let stdout = dir.0.join("stdout");
    let stderr = dir.0.join("stderr");
    let code = platform::launch(
        &dir.0, &python, &script, &argv, &stdout, &stderr, &outputs, &live,
    )?;
    if !live() {
        return Err("本轮技能授权已结束".into());
    }
    let mut remaining = OUTPUT_LIMIT;
    let mut read = |path: &Path| {
        let bytes = crate::im_codex_files::safe_file_bytes(&dir.0, path, remaining)
            .ok_or("脚本输出不存在、已被替换或超过限额")?;
        let size = bytes.len();
        let result = String::from_utf8(bytes).map_err(|_| "脚本输出必须是 UTF-8 文本")?;
        remaining -= size;
        Ok::<_, String>(result)
    };
    let out = read(&stdout)?;
    let err = read(&stderr)?;
    if code != 0 {
        return Err(format!("脚本退出码 {code}\n{err}"));
    }
    let mut files = serde_json::Map::new();
    for (name, path) in outputs {
        files.insert(name, json!(read(&path)?));
    }
    Ok(json!({"exitCode":code,"stdout":out,"stderr":err,"outputs":files}).to_string())
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::io::Read;
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt, io::AsRawHandle};
    use std::time::{Duration, Instant};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::*;
    use windows::Win32::Security::{Authorization::*, Isolation::*, *};
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::{JobObjects::*, Threading::*};

    fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain(Some(0)).collect()
    }

    fn short_path(path: &Path) -> String {
        let raw = path.to_string_lossy();
        raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned()
    }

    pub(super) fn stage_python(
        requested: &str,
        target: &Path,
        live: &impl Fn() -> bool,
    ) -> Result<PathBuf, String> {
        let exe = Path::new(requested);
        let filename = exe
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| {
                n.eq_ignore_ascii_case("python.exe") || n.eq_ignore_ascii_case("python3.exe")
            })
            .ok_or("Python 解释器路径无效")?;
        let base = exe
            .parent()
            .filter(|_| exe.is_absolute())
            .ok_or("Python 解释器须使用本地绝对路径")?;
        let base = fs::canonicalize(base).map_err(|_| "Python 解释器目录不存在")?;
        if !short_path(&base)
            .as_bytes()
            .get(1)
            .is_some_and(|b| *b == b':')
        {
            return Err("Python 解释器须使用本地磁盘上的完整安装目录".into());
        }
        let mut budget = (256 * 1024 * 1024u64, 20000usize);
        for entry in fs::read_dir(&base).map_err(|_| "无法读取 Python 安装目录")? {
            let entry = entry.map_err(|_| "无法遍历 Python 安装目录")?;
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if matches!(name.as_str(), "lib" | "dlls")
                || name == filename.to_ascii_lowercase()
                || name.ends_with(".dll")
                || name.ends_with(".zip")
                || name.ends_with("._pth")
            {
                copy_runtime(
                    &entry.path(),
                    &target.join(entry.file_name()),
                    &mut budget,
                    live,
                )?;
            }
        }
        let python = target.join(filename);
        if !python.is_file() {
            return Err("Python 解释器未成功暂存".into());
        }
        Ok(python)
    }

    fn copy_runtime(
        source: &Path,
        target: &Path,
        budget: &mut (u64, usize),
        live: &impl Fn() -> bool,
    ) -> Result<(), String> {
        if !live() {
            return Err("本轮技能授权已结束".into());
        }
        let metadata = fs::symlink_metadata(source).map_err(|_| "无法检查 Python 安装文件")?;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err("Python 安装目录包含重解析点".into());
        }
        budget.1 = budget.1.checked_sub(1).ok_or("Python 安装目录文件过多")?;
        if metadata.is_dir() {
            fs::create_dir(target).map_err(|_| "暂存 Python 目录失败")?;
            for entry in fs::read_dir(source).map_err(|_| "无法读取 Python 安装目录")? {
                let entry = entry.map_err(|_| "无法遍历 Python 安装目录")?;
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                // Runtime staging keeps the standard library. Project modules
                // must come from the selected package or its bound dependencies.
                if matches!(name.as_str(), "__pycache__" | "site-packages") {
                    continue;
                }
                copy_runtime(&entry.path(), &target.join(entry.file_name()), budget, live)?;
            }
        } else if metadata.is_file() {
            use std::os::windows::fs::OpenOptionsExt;
            let opened = fs::OpenOptions::new()
                .read(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(source)
                .map_err(|_| "打开 Python 文件失败")?;
            if opened.metadata().map_or(true, |m| {
                !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            }) {
                return Err("Python 安装文件已变更".into());
            }
            let mut output = File::create_new(target).map_err(|_| "暂存 Python 文件失败")?;
            let copied = std::io::copy(&mut opened.take(budget.0 + 1), &mut output)
                .map_err(|_| "暂存 Python 文件失败")?;
            budget.0 = budget
                .0
                .checked_sub(copied)
                .ok_or("Python 安装目录超过 256 MiB")?;
        }
        Ok(())
    }

    struct Native(HANDLE);
    impl Drop for Native {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    struct Local(*mut core::ffi::c_void);
    impl Drop for Local {
        fn drop(&mut self) {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0)));
            }
        }
    }
    struct Container {
        name: Vec<u16>,
        sid: PSID,
    }
    impl Container {
        fn create() -> Result<Self, String> {
            let name = wide(format!("AWBSkill{:032x}", rand::random::<u128>()));
            let name_ptr = PCWSTR(name.as_ptr());
            let sid = unsafe { CreateAppContainerProfile(name_ptr, name_ptr, name_ptr, None) }
                .map_err(|e| format!("无法创建 AppContainer：{e}"))?;
            Ok(Self { name, sid })
        }
    }
    impl Drop for Container {
        fn drop(&mut self) {
            unsafe {
                let _ = DeleteAppContainerProfile(PCWSTR(self.name.as_ptr()));
                FreeSid(self.sid);
            }
        }
    }

    fn grant(path: &Path, sid: PSID, rights: u32, inherit: bool) -> Result<(), String> {
        let path = wide(path);
        let path = PCWSTR(path.as_ptr());
        unsafe {
            let (mut acl, mut sd) = (std::ptr::null_mut(), PSECURITY_DESCRIPTOR::default());
            GetNamedSecurityInfoW(
                path,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(&mut acl),
                None,
                &mut sd,
            )
            .ok()
            .map_err(|e| format!("读取隔离目录权限失败：{e}"))?;
            let _sd = Local(sd.0);
            if acl.is_null() {
                return Err("隔离目录使用了空访问控制列表".into());
            }
            let access = EXPLICIT_ACCESS_W {
                grfAccessPermissions: rights,
                grfAccessMode: GRANT_ACCESS,
                grfInheritance: if inherit {
                    SUB_CONTAINERS_AND_OBJECTS_INHERIT
                } else {
                    ACE_FLAGS(0)
                },
                Trustee: TRUSTEE_W {
                    TrusteeForm: TRUSTEE_IS_SID,
                    TrusteeType: TRUSTEE_IS_UNKNOWN,
                    ptstrName: PWSTR(sid.0.cast()),
                    ..Default::default()
                },
            };
            let mut new_acl = std::ptr::null_mut();
            SetEntriesInAclW(Some(&[access]), Some(acl), &mut new_acl)
                .ok()
                .map_err(|e| format!("构造隔离目录权限失败：{e}"))?;
            let _acl = Local(new_acl.cast());
            SetNamedSecurityInfoW(
                path,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(new_acl),
                None,
            )
            .ok()
            .map_err(|e| format!("设置隔离目录权限失败：{e}"))
        }
    }

    fn label_low(path: &Path) -> Result<(), String> {
        let label = wide("S:(ML;OICI;NW;;;LW)");
        let name = wide(path);
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(label.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| format!("生成低完整性标签失败：{e}"))?;
            let _sd = Local(sd.0);
            let mut exists = windows::core::BOOL(0);
            let mut defaulted = windows::core::BOOL(0);
            let mut acl = std::ptr::null_mut();
            GetSecurityDescriptorSacl(sd, &mut exists, &mut acl, &mut defaulted)
                .map_err(|e| format!("读取低完整性标签失败：{e}"))?;
            SetNamedSecurityInfoW(
                PCWSTR(name.as_ptr()),
                SE_FILE_OBJECT,
                LABEL_SECURITY_INFORMATION,
                None,
                None,
                None,
                Some(acl),
            )
            .ok()
            .map_err(|e| format!("写入低完整性标签失败：{e}"))
        }
    }

    struct Attributes {
        _memory: Vec<usize>,
        list: LPPROC_THREAD_ATTRIBUTE_LIST,
    }
    impl Attributes {
        fn new(count: u32) -> Result<Self, String> {
            unsafe {
                let mut size = 0;
                let _ = InitializeProcThreadAttributeList(None, count, None, &mut size);
                if size == 0 {
                    return Err("进程隔离属性不可用".into());
                }
                let mut memory = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
                let list = LPPROC_THREAD_ATTRIBUTE_LIST(memory.as_mut_ptr().cast());
                InitializeProcThreadAttributeList(Some(list), count, None, &mut size)
                    .map_err(|e| format!("初始化进程隔离属性失败：{e}"))?;
                Ok(Self {
                    _memory: memory,
                    list,
                })
            }
        }
        fn set<T>(&self, attribute: u32, value: &T) -> Result<(), String> {
            unsafe {
                UpdateProcThreadAttribute(
                    self.list,
                    0,
                    attribute as usize,
                    Some((value as *const T).cast()),
                    std::mem::size_of::<T>(),
                    None,
                    None,
                )
            }
            .map_err(|e| format!("设置进程隔离属性失败：{e}"))
        }
    }
    impl Drop for Attributes {
        fn drop(&mut self) {
            unsafe {
                DeleteProcThreadAttributeList(self.list);
            }
        }
    }

    fn inheritable(file: &File) -> Result<Native, String> {
        unsafe {
            let current = GetCurrentProcess();
            let mut handle = HANDLE::default();
            DuplicateHandle(
                current,
                HANDLE(file.as_raw_handle()),
                current,
                &mut handle,
                0,
                true,
                DUPLICATE_SAME_ACCESS,
            )
            .map_err(|e| format!("重定向技能标准流失败：{e}"))?;
            Ok(Native(handle))
        }
    }

    fn quote(s: &str) -> String {
        let mut result = String::from("\"");
        let mut slashes = 0;
        for c in s.chars() {
            if c == '\\' {
                slashes += 1;
                continue;
            }
            result.extend(std::iter::repeat_n(
                '\\',
                if c == '"' { 2 * slashes + 1 } else { slashes },
            ));
            slashes = 0;
            result.push(c);
        }
        result.extend(std::iter::repeat_n('\\', 2 * slashes));
        result.push('"');
        result
    }

    fn job() -> Result<Native, String> {
        unsafe {
            let job = Native(
                CreateJobObjectW(None, PCWSTR::null())
                    .map_err(|e| format!("无法创建技能 Job Object：{e}"))?,
            );
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_JOB_MEMORY;
            limits.BasicLimitInformation.ActiveProcessLimit = 4;
            limits.JobMemoryLimit = 512 * 1024 * 1024;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
            .map_err(|e| format!("无法设置技能进程限制：{e}"))?;
            Ok(job)
        }
    }

    fn drain_job(job: &Native) -> Result<(), String> {
        unsafe {
            TerminateJobObject(job.0, 1).map_err(|e| format!("无法终止技能进程树：{e}"))?;
            for _ in 0..25 {
                let mut counts = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
                QueryInformationJobObject(
                    Some(job.0),
                    JobObjectBasicAccountingInformation,
                    (&mut counts as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    std::mem::size_of_val(&counts) as u32,
                    None,
                )
                .map_err(|e| format!("无法确认技能进程树已结束：{e}"))?;
                if counts.ActiveProcesses == 0 {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Err("回收技能进程树超时".into())
    }

    pub(super) fn launch(
        root: &Path,
        python: &Path,
        script: &Path,
        argv: &[String],
        stdout: &Path,
        stderr: &Path,
        outputs: &[(String, PathBuf)],
        live: &impl Fn() -> bool,
    ) -> Result<u32, String> {
        let container = Container::create()?;
        let read = (FILE_GENERIC_READ | FILE_GENERIC_EXECUTE).0;
        let write =
            (FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | FILE_DELETE_CHILD).0;
        grant(root, container.sid, read, false)?;
        for name in ["python", "packages", "input"] {
            grant(&root.join(name), container.sid, read, true)?;
        }
        for name in ["output", "temp"] {
            let path = root.join(name);
            label_low(&path)?;
            grant(&path, container.sid, write, true)?;
        }
        for (_, path) in outputs {
            label_low(path)?;
        }
        let stdin = File::open("NUL").map_err(|_| "技能标准输入初始化失败")?;
        let stdout_file = File::create_new(stdout).map_err(|_| "技能 stdout 初始化失败")?;
        let stderr_file = File::create_new(stderr).map_err(|_| "技能 stderr 初始化失败")?;
        let (input, output, error) = (
            inheritable(&stdin)?,
            inheritable(&stdout_file)?,
            inheritable(&stderr_file)?,
        );
        let handles = [input.0, output.0, error.0];
        let capabilities = SECURITY_CAPABILITIES {
            AppContainerSid: container.sid,
            ..Default::default()
        };
        let attributes = Attributes::new(2)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &capabilities)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
        let mut info = STARTUPINFOEXW::default();
        info.StartupInfo.cb = std::mem::size_of_val(&info) as u32;
        info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        info.StartupInfo.hStdInput = input.0;
        info.StartupInfo.hStdOutput = output.0;
        info.StartupInfo.hStdError = error.0;
        info.lpAttributeList = attributes.list;
        let application = wide(short_path(python));
        let mut components = vec![
            short_path(python),
            "-E".into(),
            "-s".into(),
            "-B".into(),
            "-X".into(),
            "utf8".into(),
            short_path(script),
        ];
        components.extend(argv.iter().cloned());
        let mut command = wide(
            components
                .iter()
                .map(|s| quote(s))
                .collect::<Vec<_>>()
                .join(" "),
        );
        if command.len() > 32767 {
            return Err("脚本命令行超过 Windows 长度上限".into());
        }
        let temp = short_path(&root.join("temp"));
        let windows = std::env::var("SystemRoot").map_err(|_| "Windows 系统目录不可用")?;
        // Windows resolves the fresh profile from LOCALAPPDATA and redirects it
        // for the AppContainer. Keep the supplied environment allowlisted.
        let local_app_data =
            std::env::var("LOCALAPPDATA").map_err(|_| "Windows 本地应用数据目录不可用")?;
        let env = wide(format!("LOCALAPPDATA={local_app_data}\0PATH={windows}\\System32\0SystemRoot={windows}\0TEMP={temp}\0TMP={temp}\0"));
        let cwd = wide(short_path(root));
        let job = job()?;
        if !live() {
            return Err("本轮技能授权已结束".into());
        }
        unsafe {
            let mut pi = PROCESS_INFORMATION::default();
            CreateProcessW(
                PCWSTR(application.as_ptr()),
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                true,
                EXTENDED_STARTUPINFO_PRESENT
                    | CREATE_SUSPENDED
                    | CREATE_NO_WINDOW
                    | CREATE_UNICODE_ENVIRONMENT,
                Some(env.as_ptr().cast()),
                PCWSTR(cwd.as_ptr()),
                &info.StartupInfo,
                &mut pi,
            )
            .map_err(|e| format!("无法在 AppContainer 启动 Python：{e}"))?;
            let (process, thread) = (Native(pi.hProcess), Native(pi.hThread));
            if let Err(error) = AssignProcessToJobObject(job.0, process.0) {
                let _ = TerminateProcess(process.0, 1);
                return Err(format!("技能进程无法加入 Job Object：{error}"));
            }
            if ResumeThread(thread.0) == u32::MAX {
                return Err("无法恢复受限技能进程".into());
            }
            let end = Instant::now() + Duration::from_secs(25);
            let result = loop {
                if !live() {
                    break Err("本轮技能授权已结束".into());
                }
                if Instant::now() >= end {
                    break Err("技能脚本执行超时".into());
                }
                let stream_size = |f: &File| f.metadata().map(|m| m.len()).unwrap_or(u64::MAX);
                let mut bytes = stream_size(&stdout_file).saturating_add(stream_size(&stderr_file));
                for (_, output) in outputs {
                    bytes = bytes
                        .saturating_add(fs::symlink_metadata(output).map(|m| m.len()).unwrap_or(0));
                }
                if bytes > OUTPUT_LIMIT as u64 {
                    break Err("脚本输出超过限额".into());
                }
                match WaitForSingleObject(process.0, 50) {
                    WAIT_OBJECT_0 => {
                        let mut code = 0;
                        break GetExitCodeProcess(process.0, &mut code)
                            .map(|_| code)
                            .map_err(|_| "无法读取脚本退出码".into());
                    }
                    WAIT_TIMEOUT => continue,
                    _ => break Err("等待技能进程失败".into()),
                }
            };
            drain_job(&job)?;
            result
        }
    }

    #[cfg(test)]
    mod tests {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/skill_sandbox_tests.rs"
        ));
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;
    pub(super) fn stage_python(
        _: &str,
        _: &Path,
        _: &impl Fn() -> bool,
    ) -> Result<PathBuf, String> {
        Err("脚本隔离仅支持 Windows".into())
    }
    pub(super) fn launch(
        _: &Path,
        _: &Path,
        _: &Path,
        _: &[String],
        _: &Path,
        _: &Path,
        _: &[(String, PathBuf)],
        _: &impl Fn() -> bool,
    ) -> Result<u32, String> {
        Err("脚本隔离仅支持 Windows".into())
    }
}
