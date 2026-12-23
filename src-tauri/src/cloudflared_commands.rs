use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_yaml::Value as Yaml;
use tauri::{AppHandle, Emitter, Manager, State};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x08000000;
const DOWNLOAD_URL: &str =
    "https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/";
const BIN_PATH_FILE: &str = "cloudflared_bin_path.txt";

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudflaredStatus {
    pub installed: bool,
    pub version: String,
    pub path: String,
    pub message: String,
    pub custom_path: bool,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelStatus {
    pub id: String,
    pub running: bool,
    pub pid: Option<u32>,
    pub local_url: Option<String>,
    pub public_url: Option<String>,
    pub mode: Option<String>,
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_id: Option<String>,
}

struct TunnelSession {
    id: String,
    pid: u32,
    mode: String,
    local_url: String,
    public_url: Option<String>,
    profile_id: Option<String>,
    child: Child,
    named: Option<NamedConnector>,
}

pub struct CloudflaredState {
    sessions: Mutex<HashMap<String, TunnelSession>>,
    named_operations: Mutex<()>,
    shutting_down: AtomicBool,
}

impl Default for CloudflaredState {
    fn default() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            named_operations: Mutex::new(()),
            shutting_down: AtomicBool::new(false),
        }
    }
}

fn hidden_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn app_data_dir() -> Result<PathBuf, String> {
    let appdata = std::env::var("APPDATA").map_err(|_| "Failed to resolve APPDATA".to_string())?;
    let dir = Path::new(&appdata).join("com.ai-workbench.app");
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create app data dir: {}", e))?;
    Ok(dir)
}

fn bin_path_file() -> Result<PathBuf, String> {
    Ok(app_data_dir()?.join(BIN_PATH_FILE))
}

fn read_custom_bin_path() -> Option<PathBuf> {
    let file = bin_path_file().ok()?;
    let content = fs::read_to_string(&file).ok()?;
    let path = PathBuf::from(content.trim());
    if path.is_file() {
        Some(path)
    } else {
        None
    }
}

fn write_custom_bin_path(path: &Path) -> Result<(), String> {
    let file = bin_path_file()?;
    fs::write(&file, path.to_string_lossy().as_bytes())
        .map_err(|e| format!("保存 cloudflared 路径失败: {}", e))
}

fn clear_custom_bin_path() -> Result<(), String> {
    let file = bin_path_file()?;
    if file.exists() {
        fs::remove_file(&file).map_err(|e| format!("清除路径失败: {}", e))?;
    }
    Ok(())
}

fn validate_bin_path(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err("所选路径不是文件或不存在".to_string());
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    #[cfg(target_os = "windows")]
    {
        if name != "cloudflared.exe" && name != "cloudflared" {
            return Err("请选择 cloudflared.exe".to_string());
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if name != "cloudflared" {
            return Err("请选择名为 cloudflared 的可执行文件".to_string());
        }
    }
    cloudflared_version_at(&path.to_string_lossy())?;
    Ok(())
}

fn resolve_cloudflared() -> Result<(String, String), String> {
    if let Some(custom) = read_custom_bin_path() {
        let path = custom.to_string_lossy().to_string();
        match cloudflared_version_at(&path) {
            Ok(ver) => return Ok((path, ver)),
            Err(e) => {
                // Stale custom path — fall through to PATH, but keep file for UI clear
                let _ = e;
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let output = hidden_cmd("cmd")
            .args(["/c", "where", "cloudflared"])
            .output()
            .map_err(|e| format!("查找 cloudflared 失败: {}", e))?;
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            if !path.is_empty() {
                let ver = cloudflared_version_at(&path).unwrap_or_default();
                return Ok((path, ver));
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let output = hidden_cmd("which")
            .arg("cloudflared")
            .output()
            .map_err(|e| format!("查找 cloudflared 失败: {}", e))?;
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                let ver = cloudflared_version_at(&path).unwrap_or_default();
                return Ok((path, ver));
            }
        }
    }

    // Fallback: try bare name
    let ver = cloudflared_version_at("cloudflared");
    if let Ok(v) = ver {
        return Ok(("cloudflared".to_string(), v));
    }

    Err("未找到 cloudflared。可用 winget 安装，或点击「选择程序」指定已下载的 exe。".to_string())
}

fn cloudflared_version_at(bin: &str) -> Result<String, String> {
    let output = hidden_cmd(bin)
        .arg("--version")
        .output()
        .map_err(|e| format!("执行 cloudflared --version 失败: {}", e))?;
    if !output.status.success() {
        return Err("cloudflared --version 失败".to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        let err = String::from_utf8_lossy(&output.stderr);
        let line = err.lines().next().unwrap_or("").trim();
        if line.is_empty() {
            return Err("无法解析版本".to_string());
        }
        return Ok(line.to_string());
    }
    Ok(line.to_string())
}

fn extract_trycloudflare_url(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let start = lower.find("https://")?;
    let rest_lower = &lower[start..];
    let end_rel = rest_lower.find(".trycloudflare.com")?;
    let end = start + end_rel + ".trycloudflare.com".len();
    let candidate = &line[start..end];
    let host = candidate.strip_prefix("https://")?;
    if host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        Some(candidate.to_string())
    } else {
        None
    }
}

fn normalize_local_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("本地 URL 不能为空".to_string());
    }
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.chars().all(|c| c.is_ascii_digit()) {
        format!("http://localhost:{}", trimmed)
    } else {
        format!("http://{}", trimmed)
    };
    let parsed = url::Url::parse(&with_scheme).map_err(|e| format!("无效 URL: {}", e))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("仅支持 http/https".to_string());
    }
    // cloudflared 的 ingress 不支持带路径的 origin service（连末尾 `/` 都算）：
    // "http://localhost:1420/" 会让隧道启动失败并退出，所以这里拦下并去掉末尾斜杠。
    if parsed.path().len() > 1 {
        return Err(format!(
            "本地 URL 不能带路径（cloudflared ingress 不支持）：{}，请填形如 http://localhost:{} 的地址",
            with_scheme,
            parsed.port().map(|p| p.to_string()).unwrap_or_default()
        ));
    }
    Ok(with_scheme.trim_end_matches('/').to_string())
}

/// Split a registered browser command (`"C:\browser.exe" -- "%1"`) into the
/// executable and arguments, with `%1` replaced by the URL.
///
/// `rundll32 url.dll,FileProtocolHandler` ignores the user's default browser
/// on current Windows and always opens Edge. The https UserChoice command is
/// the association Windows itself shows in Settings.
fn browser_command_args(template: &str, url: &str) -> Option<(String, Vec<String>)> {
    let template = template.trim();
    if template.is_empty() {
        return None;
    }
    let (exe, rest) = if let Some(stripped) = template.strip_prefix('"') {
        let end = stripped.find('"')?;
        (stripped[..end].to_string(), stripped[end + 1..].trim())
    } else {
        let mut parts = template.splitn(2, char::is_whitespace);
        (parts.next()?.to_string(), parts.next().unwrap_or("").trim())
    };
    if exe.is_empty() {
        return None;
    }
    let mut args = Vec::new();
    let mut replaced = false;
    for token in split_command_args(rest) {
        if token.eq_ignore_ascii_case("%1") || token.eq_ignore_ascii_case("%l") {
            args.push(url.to_string());
            replaced = true;
        } else if token.contains("%1") || token.contains("%L") || token.contains("%l") {
            args.push(
                token
                    .replace("%1", url)
                    .replace("%L", url)
                    .replace("%l", url),
            );
            replaced = true;
        } else {
            args.push(token);
        }
    }
    if !replaced {
        args.push(url.to_string());
    }
    Some((exe, args))
}

fn split_command_args(rest: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in rest.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

#[cfg(target_os = "windows")]
fn safe_prog_id(id: &str) -> bool {
    let mut chars = id.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && id.len() <= 80
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

#[cfg(target_os = "windows")]
fn reg_sz(
    root: windows::Win32::System::Registry::HKEY,
    path: &str,
    value_name: Option<&str>,
) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};

    let path_w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let name_w: Vec<u16> = value_name
        .unwrap_or("")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let name = match value_name {
        Some(_) => PCWSTR(name_w.as_ptr()),
        None => PCWSTR::null(),
    };
    let mut bytes: u32 = 0;
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(path_w.as_ptr()),
            name,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
    };
    if status.is_err() || bytes < 2 {
        return None;
    }
    let mut buf = vec![0u16; bytes as usize / 2 + 1];
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(path_w.as_ptr()),
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.is_err() {
        return None;
    }
    let len = (bytes as usize / 2).saturating_sub(1);
    let text = String::from_utf16_lossy(&buf[..len]);
    let text = text.trim_end_matches('\u{0}').trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

#[cfg(target_os = "windows")]
fn default_browser_command(url: &str) -> Option<(String, Vec<String>)> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    let prog_id = reg_sz(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        Some("ProgId"),
    )?;
    if !safe_prog_id(&prog_id) {
        return None;
    }
    let rel = format!(r"Software\Classes\{prog_id}\shell\open\command");
    let template =
        reg_sz(HKEY_CURRENT_USER, &rel, None).or_else(|| reg_sz(HKEY_LOCAL_MACHINE, &rel, None))?;
    browser_command_args(&template, url)
}

pub(crate) fn open_url(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let (exe, args) =
            default_browser_command(url).ok_or_else(|| "没有读到系统默认浏览器".to_string())?;
        let mut cmd = Command::new(exe);
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.args(args)
            .spawn()
            .map_err(|e| format!("打开链接失败: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("打开链接失败: {}", e))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("打开链接失败: {}", e))?;
        Ok(())
    }
}

/// Local `file://` only — empty/localhost host, non-empty path. Blocks UNC
/// `file://server/share` so this IPC cannot be used to open network paths.
fn is_local_file_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url.trim()) else {
        return false;
    };
    if parsed.scheme() != "file" {
        return false;
    }
    let host_ok = match parsed.host_str() {
        None => true,
        Some(h) => h.is_empty() || h.eq_ignore_ascii_case("localhost"),
    };
    if !host_ok {
        return false;
    }
    let path = parsed.path().trim();
    !path.is_empty() && path != "/"
}

/// Open a URL in the default browser. Allows http(s) and local `file://`
/// (for 常用站点 local HTML tools). Other schemes stay blocked so the IPC
/// entry point cannot launch arbitrary programs.
#[tauri::command]
pub fn open_in_browser(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    let lower = trimmed.to_lowercase();
    let ok =
        lower.starts_with("http://") || lower.starts_with("https://") || is_local_file_url(trimmed);
    if !ok {
        return Err("仅支持打开 http(s) 或本地 file:// 链接".to_string());
    }
    open_url(trimmed)
}

#[tauri::command]
pub async fn cloudflared_status() -> Result<CloudflaredStatus, String> {
    tokio::task::spawn_blocking(cloudflared_status_sync)
        .await
        .map_err(|e| format!("Task failed: {e}"))
}

fn cloudflared_status_sync() -> CloudflaredStatus {
    let custom = read_custom_bin_path().is_some();
    match resolve_cloudflared() {
        Ok((path, version)) => {
            let using_custom = custom
                && read_custom_bin_path()
                    .map(|p| p.to_string_lossy() == path)
                    .unwrap_or(false);
            CloudflaredStatus {
                installed: true,
                version,
                path,
                message: if using_custom {
                    "已安装（自定义路径）".to_string()
                } else {
                    "已安装".to_string()
                },
                custom_path: using_custom,
            }
        }
        Err(message) => CloudflaredStatus {
            installed: false,
            version: String::new(),
            path: read_custom_bin_path()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            message,
            custom_path: custom,
        },
    }
}

#[tauri::command]
pub async fn cloudflared_pick_binary() -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(cloudflared_pick_binary_sync)
        .await
        .map_err(|e| format!("Task failed: {e}"))?
}

fn cloudflared_pick_binary_sync() -> Result<Option<String>, String> {
    let mut dialog = rfd::FileDialog::new().set_title("选择 cloudflared 可执行文件");
    #[cfg(target_os = "windows")]
    {
        dialog = dialog.add_filter("cloudflared", &["exe"]);
    }
    let Some(path) = dialog.pick_file() else {
        return Ok(None);
    };
    validate_bin_path(&path)?;
    write_custom_bin_path(&path)?;
    Ok(Some(path.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn cloudflared_set_binary_path(path: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || cloudflared_set_binary_path_sync(path))
        .await
        .map_err(|e| format!("Task failed: {e}"))?
}

fn cloudflared_set_binary_path_sync(path: String) -> Result<String, String> {
    let p = PathBuf::from(path.trim());
    validate_bin_path(&p)?;
    write_custom_bin_path(&p)?;
    let ver = cloudflared_version_at(&p.to_string_lossy())?;
    Ok(format!("已设置: {} ({})", p.display(), ver))
}

#[tauri::command]
pub fn cloudflared_clear_binary_path() -> Result<String, String> {
    clear_custom_bin_path()?;
    Ok("已清除自定义路径，将使用 PATH 中的 cloudflared".to_string())
}

#[tauri::command]
pub async fn cloudflared_install() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        let result = tokio::task::spawn_blocking(|| {
            let output = hidden_cmd("cmd")
                .args([
                    "/c",
                    "winget",
                    "install",
                    "--id",
                    "Cloudflare.cloudflared",
                    "-e",
                    "--accept-package-agreements",
                    "--accept-source-agreements",
                ])
                .output()
                .map_err(|e| format!("启动 winget 失败: {}", e))?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            if output.status.success()
                || stdout.to_ascii_lowercase().contains("already installed")
                || stderr.to_ascii_lowercase().contains("already installed")
            {
                Ok("安装完成，请点击刷新检测版本".to_string())
            } else {
                Err(format!(
                    "winget 安装失败。stdout: {} stderr: {}",
                    stdout.trim(),
                    stderr.trim()
                ))
            }
        })
        .await
        .map_err(|e| format!("安装任务失败: {}", e))??;
        Ok(result)
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("当前系统请通过官方文档安装 cloudflared，然后点刷新".to_string())
    }
}

fn normalize_hostname(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let host = trimmed
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    if host.is_empty() || !host.contains('.') {
        return Err("请填写有效的二级域名，例如 dev.example.com".to_string());
    }
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return Err("域名包含非法字符".to_string());
    }
    Ok(host)
}

fn public_url_from_hostname(hostname: &str) -> String {
    format!("https://{}", hostname)
}

fn quick_session_id(local_url: &str) -> String {
    format!("quick:{}", local_url)
}

struct RuntimeConfig(PathBuf);

impl RuntimeConfig {
    fn write(config: &Yaml) -> Result<Self, String> {
        let dir = app_data_dir()?.join("cloudflared-runtime");
        fs::create_dir_all(&dir).map_err(|e| format!("创建隧道运行配置目录失败: {e}"))?;
        let content = serde_yaml::to_string(config).map_err(|_| "无法生成隧道运行配置")?;
        let path = dir.join(format!("{:016x}.yml", rand::random::<u64>()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&path)
            .map_err(|e| format!("创建隧道运行配置失败: {e}"))?;
        let config = Self(path);
        let result = file.write_all(content.as_bytes());
        drop(file);
        result.map_err(|e| format!("写入隧道运行配置失败: {e}"))?;
        Ok(config)
    }
}

impl Drop for RuntimeConfig {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[derive(Clone)]
struct NamedRoute {
    id: String,
    host: String,
    local_url: String,
    rules: Vec<Yaml>,
}

#[derive(Clone)]
struct NamedSource {
    tunnel_id: String,
    path: Option<PathBuf>,
    config: Yaml,
}

struct NamedConnector {
    source: NamedSource,
    routes: BTreeMap<String, NamedRoute>,
    protocol: Option<String>,
    bin: String,
    _config_file: RuntimeConfig,
}

fn uuid_key(value: &str) -> Option<String> {
    let value = value.trim();
    (value.len() == 36
        && value.bytes().enumerate().all(|(i, byte)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        }))
    .then(|| value.to_ascii_lowercase())
}

fn token_tunnel_id(token: &str) -> Option<String> {
    let decoded = STANDARD.decode(token.trim()).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    uuid_key(value.get("t")?.as_str()?)
}

fn rules_for_host(config: &Yaml, host: &str) -> Result<Vec<Yaml>, String> {
    let ingress = config
        .get("ingress")
        .and_then(Yaml::as_sequence)
        .ok_or("配置文件缺少 ingress 规则")?;
    let mut rules = Vec::new();
    for rule in ingress {
        let Some(name) = rule.get("hostname").and_then(Yaml::as_str) else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        let matches = name == host
            || name.strip_prefix('*').is_some_and(|suffix| {
                suffix.starts_with('.') && host.len() > suffix.len() && host.ends_with(suffix)
            });
        if matches {
            let mut rule = rule.clone();
            // Pin wildcard matches to this binding's hostname so other subdomains stay disabled.
            rule["hostname"] = host.into();
            rules.push(rule);
        }
    }
    if rules.is_empty() {
        Err(format!(
            "配置文件中没有 {host} 的独立路由，请先在绑定详情配置域名路由。"
        ))
    } else {
        Ok(rules)
    }
}

fn runtime_ingress(mut config: Yaml, mut rules: Vec<Yaml>) -> Yaml {
    let mut catch_all = serde_yaml::Mapping::new();
    catch_all.insert("service".into(), "http_status:404".into());
    rules.push(Yaml::Mapping(catch_all));
    config["ingress"] = Yaml::Sequence(rules);
    config
}

fn check_active_ingress(actual: &serde_json::Value, expected: &Yaml) -> Result<(), String> {
    if actual
        .get("version")
        .and_then(serde_json::Value::as_i64)
        .is_some_and(|version| version >= 0)
    {
        return Err(
            "此隧道由 Cloudflare 远程管理。请为此域名配置独立隧道后使用 Token 模式。".into(),
        );
    }
    let actual = actual
        .pointer("/config/ingress")
        .and_then(serde_json::Value::as_array)
        .ok_or("cloudflared 未返回生效路由")?;
    let expected = expected.as_sequence().ok_or("隧道运行配置缺少路由")?;
    let matches = actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(actual, expected)| {
            ["hostname", "path"].iter().all(|key| {
                actual
                    .get(*key)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    == expected.get(*key).and_then(Yaml::as_str).unwrap_or("")
            }) && (expected.get("service").and_then(Yaml::as_str) != Some("http_status:404")
                || actual.get("service").and_then(serde_json::Value::as_str)
                    == Some("http_status:404"))
        });
    if matches {
        Ok(())
    } else {
        Err("cloudflared 的生效路由与已选域名不一致，已停止这次启动".into())
    }
}

fn check_remote_ingress(actual: &serde_json::Value, hostname: &str) -> Result<(), String> {
    let rules = actual
        .pointer("/config/ingress")
        .and_then(serde_json::Value::as_array)
        .ok_or("Cloudflare 未返回远程域名路由")?;
    let mut matched = false;
    for rule in rules {
        let host = rule
            .get("hostname")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let service = rule
            .get("service")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if host.eq_ignore_ascii_case(hostname) {
            matched = true;
        } else if !(host.is_empty() && service.starts_with("http_status:")) {
            return Err(
                "此 Token 对应的远程隧道包含其它域名路由，请为当前域名配置独立隧道后重试".into(),
            );
        }
    }
    if matched {
        Ok(())
    } else {
        Err(format!("Cloudflare 远程隧道未配置 {hostname} 的路由"))
    }
}

fn session_to_status(session: &TunnelSession) -> TunnelStatus {
    TunnelStatus {
        id: session.id.clone(),
        running: true,
        pid: Some(session.pid),
        local_url: if session.local_url.is_empty() {
            None
        } else {
            Some(session.local_url.clone())
        },
        public_url: session.public_url.clone(),
        mode: Some(session.mode.clone()),
        profile_id: session.profile_id.clone(),
        log_id: None,
    }
}

fn binding_statuses(session: &TunnelSession) -> Vec<TunnelStatus> {
    let Some(named) = &session.named else {
        return vec![session_to_status(session)];
    };
    named
        .routes
        .values()
        .map(|route| TunnelStatus {
            id: route.id.clone(),
            running: true,
            pid: Some(session.pid),
            local_url: Some(route.local_url.clone()),
            public_url: Some(public_url_from_hostname(&route.host)),
            mode: Some("named".into()),
            profile_id: Some(route.id.clone()),
            log_id: Some(session.id.clone()),
        })
        .collect()
}

/// Remove exited children from the map. Caller must hold the lock.
fn reap_exited(sessions: &mut HashMap<String, TunnelSession>) {
    let dead: Vec<String> = sessions
        .iter_mut()
        .filter_map(|(id, session)| match session.child.try_wait() {
            Ok(Some(_)) => Some(id.clone()),
            _ => None,
        })
        .collect();
    for id in dead {
        sessions.remove(&id);
    }
}

fn ensure_id_free(sessions: &HashMap<String, TunnelSession>, id: &str) -> Result<(), String> {
    if sessions.contains_key(id) {
        return Err("该隧道已在运行".to_string());
    }
    Ok(())
}

fn kill_session(mut session: TunnelSession) -> u32 {
    let pid = session.pid;
    let _ = session.child.kill();
    let _ = session.child.wait();
    pid
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CloudflaredLogEvent {
    id: String,
    tag: String,
    line: String,
}

/// Known cloudflared startup failures worth a plain-Chinese fix hint, emitted as
/// an extra log line right after the offending one — the raw error alone sent a
/// user hunting through Cloudflare docs for what 1033 meant.
fn explain_cloudflared_line(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("error code: 1015") || lower.contains("429 too many requests") {
        return Some(
            "[cloudflared] Cloudflare 临时隧道服务限流（HTTP 429 / 1015），尚未分配公网地址。请暂停重复创建，等待约 10 分钟后再手动重试；短间隔重试会延长封锁。需要持续使用可改用固定域名的命名隧道。调整本地端口或连接协议不能解除此限流。".into(),
        );
    }
    if lower.contains("failed to parse quick tunnel id") {
        return Some(
            "[cloudflared] Cloudflare 的临时隧道创建响应未提供可解析的隧道 ID，未生成公网地址。请稍后手动重试。".into(),
        );
    }
    if lower.contains("the last ingress rule must match all urls") {
        return Some(
            "[cloudflared] config.yml 的 ingress 缺少兜底规则：最后一条不能带 hostname/path。在文件末尾补一行 `- service: http_status:404`（缩进与上一条对齐）后重新启动".into(),
        );
    }
    if lower.contains("invalid tunnel token") || lower.contains("token is not valid") {
        return Some(
            "[cloudflared] Tunnel Token 无效或已过期：到 Cloudflare Zero Trust 重新复制 token 并更新绑定".into(),
        );
    }
    if lower.contains("credentials file")
        && (lower.contains("not found") || lower.contains("no such file"))
    {
        return Some(
            "[cloudflared] 找不到隧道凭据文件：检查 config.yml 里 credentials-file 指向的 <隧道ID>.json 是否存在".into(),
        );
    }
    None
}

fn emit_log(app: &AppHandle, id: &str, tag: &str, line: &str) {
    let _ = app.emit(
        "cloudflared-log",
        CloudflaredLogEvent {
            id: id.to_string(),
            tag: tag.to_string(),
            line: line.to_string(),
        },
    );
}

fn spawn_log_readers(
    app: AppHandle,
    stdout: Option<std::process::ChildStdout>,
    stderr: Option<std::process::ChildStderr>,
    session_id: String,
    log_tag: String,
    parse_trycloudflare: bool,
    registered: Option<mpsc::SyncSender<()>>,
) {
    fn spawn_one<R: std::io::Read + Send + 'static>(
        app: AppHandle,
        stream: Option<R>,
        session_id: String,
        log_tag: String,
        parse_trycloudflare: bool,
        announce_exit: bool,
        registered: Option<mpsc::SyncSender<()>>,
    ) {
        if let Some(stream) = stream {
            thread::spawn(move || {
                let reader = BufReader::new(stream);
                for line in reader.lines().map_while(Result::ok) {
                    if line.contains("Registered tunnel connection") {
                        if let Some(sender) = &registered {
                            let _ = sender.try_send(());
                        }
                    }
                    emit_log(&app, &session_id, &log_tag, &line);
                    if let Some(hint) = explain_cloudflared_line(&line) {
                        emit_log(&app, &session_id, &log_tag, &hint);
                    }
                    if parse_trycloudflare {
                        if let Some(url) = extract_trycloudflare_url(&line) {
                            if let Some(state) = app.try_state::<CloudflaredState>() {
                                if let Ok(mut guard) = state.sessions.lock() {
                                    if let Some(session) = guard.get_mut(&session_id) {
                                        session.public_url = Some(url.clone());
                                    }
                                }
                            }
                            let _ = app.emit(
                                "cloudflared-url",
                                serde_json::json!({ "id": session_id, "url": url }),
                            );
                        }
                    }
                }
                // Stream EOF means the cloudflared process is gone. Announce it once
                // (stderr reader only) so the log panel explains an incoming 1033.
                if announce_exit && registered.is_none() {
                    emit_log(
                        &app,
                        &session_id,
                        &log_tag,
                        if parse_trycloudflare {
                            "[cloudflared] 临时隧道进程已退出，分享链接不可用；请查看本次创建请求的错误信息"
                        } else {
                            "[cloudflared] 进程已退出，隧道不再在线（访问绑定域名会报 1033 Argo Tunnel error）"
                        },
                    );
                }
            });
        }
    }
    spawn_one(
        app.clone(),
        stdout,
        session_id.clone(),
        log_tag.clone(),
        parse_trycloudflare,
        false,
        registered.clone(),
    );
    spawn_one(
        app,
        stderr,
        session_id,
        log_tag,
        parse_trycloudflare,
        true,
        registered,
    );
}

#[tauri::command]
pub fn cloudflared_open_download() -> Result<(), String> {
    open_url(DOWNLOAD_URL)
}

#[tauri::command]
pub fn cloudflared_tunnel_status(state: State<'_, CloudflaredState>) -> Vec<TunnelStatus> {
    let mut guard = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
    reap_exited(&mut guard);
    guard.values().flat_map(binding_statuses).collect()
}

/// Only forward values cloudflared accepts; empty / "auto" keeps the default
/// edge-protocol negotiation. HTTP2 is the escape hatch when QUIC (UDP 7844)
/// is throttled or blocked — a common cause of tunnels that never register.
fn push_protocol(cmd: &mut std::process::Command, protocol: Option<&str>) {
    let p = protocol.unwrap_or("").trim().to_ascii_lowercase();
    if p == "http2" || p == "quic" {
        cmd.args(["--protocol", &p]);
    }
}

#[tauri::command]
pub async fn cloudflared_start_quick_tunnel(
    app: AppHandle,
    local_url: String,
    protocol: Option<String>,
) -> Result<TunnelStatus, String> {
    tokio::task::spawn_blocking(move || {
        cloudflared_start_quick_tunnel_sync(app, local_url, protocol)
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Blocking core: resolves the cloudflared binary (`where` + `--version`) and spawns
/// the tunnel with its log readers. A synchronous command runs all of that on the
/// main thread, which is what freezes the window.
fn cloudflared_start_quick_tunnel_sync(
    app: AppHandle,
    local_url: String,
    protocol: Option<String>,
) -> Result<TunnelStatus, String> {
    let state = app.state::<CloudflaredState>();
    let local = normalize_local_url(&local_url)?;
    let id = quick_session_id(&local);
    let log_tag = {
        let port = local
            .rsplit(':')
            .next()
            .unwrap_or("quick")
            .trim_matches(|c: char| !c.is_ascii_digit());
        format!("quick:{}", if port.is_empty() { "url" } else { port })
    };

    {
        let mut guard = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
        reap_exited(&mut guard);
        ensure_id_free(&guard, &id)?;
    }

    let (bin, _) = resolve_cloudflared()?;
    // Quick tunnels still auto-load %USERPROFILE%\.cloudflared\config.yml. If that
    // file has a catch-all ingress, the trycloudflare hostname falls through to 404.
    // Point --config at a comment-only file so the default is skipped. Older builds
    // wrote `tunnel: quick-tunnel-placeholder`; always overwrite that leftover.
    let empty_cfg = std::env::temp_dir().join("cloudflared-quick-noiningress.yml");
    fs::write(
        &empty_cfg,
        "# empty: keep quick tunnels away from ~/.cloudflared/config.yml\n",
    )
    .map_err(|e| format!("写入临时隧道空配置失败: {e}"))?;
    let mut cmd = hidden_cmd(&bin);
    cmd.args([
        "tunnel",
        "--no-autoupdate",
        "--config",
        &empty_cfg.to_string_lossy(),
        "--url",
        &local,
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    push_protocol(&mut cmd, protocol.as_deref());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 cloudflared 失败: {}（确认已安装并在 PATH 中）", e))?;
    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let status = {
        let mut guard = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
        reap_exited(&mut guard);
        if state.shutting_down.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("应用正在退出".into());
        }
        if let Err(e) = ensure_id_free(&guard, &id) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        let session = TunnelSession {
            id: id.clone(),
            pid,
            mode: "quick".to_string(),
            local_url: local.clone(),
            public_url: None,
            profile_id: None,
            child,
            named: None,
        };
        let st = session_to_status(&session);
        guard.insert(id.clone(), session);
        st
    };

    spawn_log_readers(app, stdout, stderr, id, log_tag, true, None);
    Ok(status)
}

#[tauri::command]
pub async fn cloudflared_pick_config() -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(cloudflared_pick_config_sync)
        .await
        .map_err(|e| format!("Task failed: {e}"))?
}

fn cloudflared_pick_config_sync() -> Result<Option<String>, String> {
    let mut dialog = rfd::FileDialog::new().set_title("选择 cloudflared config.yml");
    dialog = dialog.add_filter("YAML", &["yml", "yaml"]);
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let default_dir = PathBuf::from(home).join(".cloudflared");
        if default_dir.is_dir() {
            dialog = dialog.set_directory(default_dir);
        }
    }
    let Some(path) = dialog.pick_file() else {
        return Ok(None);
    };
    if !path.is_file() {
        return Err("所选配置文件不存在".to_string());
    }
    Ok(Some(path.to_string_lossy().to_string()))
}

fn read_named_source(row: &crate::db_commands::SqlRow) -> Result<NamedSource, String> {
    let field = |key| {
        row.columns
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
    };
    let raw_path = field("config_path");
    if field("auth_mode") == "config" || (field("auth_mode").is_empty() && !raw_path.is_empty()) {
        if raw_path.is_empty() {
            return Err("请选择 config.yml 路径".into());
        }
        let path = fs::canonicalize(raw_path).map_err(|e| format!("无法打开配置文件: {e}"))?;
        let text = fs::read_to_string(&path).map_err(|e| format!("读取配置文件失败: {e}"))?;
        let mut config: Yaml = serde_yaml::from_str(&text).map_err(|_| "config.yml 格式无效")?;
        if ["token", "token-file"]
            .iter()
            .any(|key| config.get(*key).is_some())
        {
            return Err(
                "该配置使用远程路由，请使用 Token 模式，并为每个域名使用独立的 Cloudflare 隧道"
                    .into(),
            );
        }
        // Runtime YAML lives in the application data directory, so local file
        // references must keep resolving relative to the original configuration.
        for key in ["credentials-file", "origincert"] {
            if let Some(location) = config.get(key).and_then(Yaml::as_str) {
                let location = Path::new(location);
                if location.is_relative() {
                    let absolute = path.parent().unwrap_or(Path::new(".")).join(location);
                    config[key] = absolute.to_string_lossy().to_string().into();
                }
            }
        }
        // The tunnel can be named in YAML. Resolve to its UUID from the matching credentials when needed.
        let name = config
            .get("tunnel")
            .and_then(Yaml::as_str)
            .ok_or("配置文件缺少 tunnel 字段")?;
        let tunnel_id = uuid_key(name)
            .or_else(|| {
                let location = config.get("credentials-file")?.as_str()?;
                let credentials = fs::read_to_string(location).ok()?;
                let json: serde_json::Value = serde_json::from_str(&credentials).ok()?;
                uuid_key(json.get("TunnelID")?.as_str()?)
            })
            .ok_or("请在配置文件中填写隧道 UUID，或提供含 TunnelID 的凭据文件")?;
        config["tunnel"] = tunnel_id.clone().into();
        Ok(NamedSource {
            tunnel_id,
            path: Some(path),
            config,
        })
    } else {
        let token = field("token");
        let tunnel_id = token_tunnel_id(token)
            .ok_or("Tunnel Token 无效，请重新复制 Cloudflare 提供的 Token")?;
        let mut config = serde_yaml::Mapping::new();
        config.insert("token".into(), token.into());
        Ok(NamedSource {
            tunnel_id,
            path: None,
            config: Yaml::Mapping(config),
        })
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedBindingFailure {
    id: String,
    error: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedBindingResult {
    failed: Vec<NamedBindingFailure>,
    cancelled: bool,
}

struct NamedChange {
    source: NamedSource,
    routes: BTreeMap<String, NamedRoute>,
    ids: Vec<String>,
}

fn spawn_named_session(
    app: &AppHandle,
    source: NamedSource,
    routes: BTreeMap<String, NamedRoute>,
    protocol: Option<String>,
    bin: String,
    request_id: &str,
) -> Result<TunnelSession, String> {
    let running_config = if source.path.is_some() {
        let rules = routes
            .values()
            .flat_map(|route| route.rules.iter().cloned())
            .collect();
        runtime_ingress(source.config.clone(), rules)
    } else {
        source.config.clone()
    };
    let config_file = RuntimeConfig::write(&running_config)?;
    // cloudflared exposes the actual loaded rules on its loopback metrics endpoint.
    let metrics = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map_err(|e| format!("分配隧道状态端口失败: {e}"))?;
    let mut cmd = hidden_cmd(&bin);
    if let Some(directory) = source.path.as_ref().and_then(|path| path.parent()) {
        cmd.current_dir(directory);
    }
    cmd.args(["tunnel", "--no-autoupdate", "--config"])
        .arg(&config_file.0);
    cmd.args(["--metrics", &metrics.to_string()]);
    cmd.arg("run");
    push_protocol(&mut cmd, protocol.as_deref());
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("无法启动 cloudflared: {e}"))?;
    let id = format!("named:{}", source.tunnel_id);
    let pid = child.id();
    let (registered, ready) = mpsc::sync_channel(1);
    spawn_log_readers(
        app.clone(),
        child.stdout.take(),
        child.stderr.take(),
        id.clone(),
        id.clone(),
        false,
        Some(registered),
    );
    let remote_hostname = if source.path.is_none() {
        routes.values().next().map(|route| route.host.clone())
    } else {
        None
    };
    let session = TunnelSession {
        id,
        pid,
        mode: "named".into(),
        local_url: String::new(),
        public_url: None,
        profile_id: None,
        child,
        named: Some(NamedConnector {
            source,
            routes,
            protocol,
            bin,
            _config_file: config_file,
        }),
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let state = app.state::<CloudflaredState>();
    let failure = loop {
        if state.shutting_down.load(Ordering::Relaxed)
            || crate::cancellation::is_cancelled(request_id)
        {
            break "已取消";
        }
        match ready.recv_timeout(Duration::from_millis(100)) {
            Ok(()) => {
                if let Err(error) = verify_runtime_routes(
                    metrics,
                    &running_config,
                    remote_hostname.as_deref(),
                    request_id,
                ) {
                    kill_session(session);
                    return Err(error);
                }
                return Ok(session);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break "cloudflared 在连接成功前已退出，请查看日志"
            }
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                break "连接 Cloudflare 超时，请查看日志"
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    kill_session(session);
    Err(failure.into())
}

fn verify_runtime_routes(
    metrics: SocketAddr,
    expected: &Yaml,
    remote_hostname: Option<&str>,
    request_id: &str,
) -> Result<(), String> {
    use std::io::Read;
    let timeout = Duration::from_secs(2);
    let read_config = || -> Option<serde_json::Value> {
        let mut stream = TcpStream::connect_timeout(&metrics, timeout).ok()?;
        stream.set_read_timeout(Some(timeout)).ok()?;
        stream.set_write_timeout(Some(timeout)).ok()?;
        stream
            .write_all(b"GET /config HTTP/1.0\r\nHost: localhost\r\n\r\n")
            .ok()?;
        let mut response = String::new();
        stream
            .take(1024 * 1024)
            .read_to_string(&mut response)
            .ok()?;
        let (_, json) = response.split_once("\r\n\r\n")?;
        serde_json::from_str(json).ok()
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if crate::cancellation::is_cancelled(request_id) {
            return Err("已取消".into());
        }
        if let Some(actual) = read_config() {
            if let Some(host) = remote_hostname {
                if actual
                    .get("version")
                    .and_then(serde_json::Value::as_i64)
                    .is_some_and(|version| version >= 0)
                {
                    return check_remote_ingress(&actual, host);
                }
            } else {
                return check_active_ingress(&actual, &expected["ingress"]);
            }
        }
        if Instant::now() >= deadline {
            return Err("无法读取 cloudflared 的生效路由，请查看日志".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn apply_named_change(
    app: &AppHandle,
    state: &CloudflaredState,
    change: NamedChange,
    protocol: Option<String>,
    bin: Option<String>,
    request_id: &str,
) -> Result<(), String> {
    let key = format!("named:{}", change.source.tunnel_id);
    // End the old connector before registering its replacement. Cloudflare can
    // send any hostname to any replica of a tunnel, so two rule sets must not overlap.
    let old = drain_one_session(state, &key);
    let previous = old
        .as_ref()
        .and_then(|session| session.named.as_ref())
        .map(|named| {
            (
                named.source.clone(),
                named.routes.clone(),
                named.protocol.clone(),
                named.bin.clone(),
            )
        });
    let bin = bin.or_else(|| previous.as_ref().map(|value| value.3.clone()));
    if let Some(session) = old {
        kill_session(session);
    }
    if change.routes.is_empty() {
        return Ok(());
    }
    let bin = bin.ok_or("未找到 cloudflared 程序")?;
    match spawn_named_session(app, change.source, change.routes, protocol, bin, request_id) {
        Ok(session) => {
            state
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, session);
            Ok(())
        }
        Err(error) => {
            if let Some((source, routes, protocol, bin)) =
                previous.filter(|_| !state.shutting_down.load(Ordering::Relaxed))
            {
                return match spawn_named_session(app, source, routes, protocol, bin, "") {
                    Ok(restored) => {
                        state
                            .sessions
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(key, restored);
                        Err(format!("{error}，已恢复原先启用的域名"))
                    }
                    Err(restore_error) => {
                        Err(format!("{error}，原有域名恢复失败: {restore_error}"))
                    }
                };
            }
            Err(error)
        }
    }
}

#[tauri::command]
pub async fn cloudflared_set_named_bindings(
    app: AppHandle,
    ids: Vec<String>,
    enabled: bool,
    protocol: Option<String>,
    request_id: String,
) -> Result<NamedBindingResult, String> {
    let guard = crate::cancellation::CancelGuard::new(&request_id);
    let rows = if enabled {
        crate::db_commands::db_load(
            app.state(),
            crate::db_commands::DbTable::CloudflaredProfiles,
        )
        .await?
    } else {
        Vec::new()
    };
    let request = request_id.clone();
    let result = tokio::task::spawn_blocking(move || {
        set_named_bindings(&app, ids, enabled, protocol, rows, &request)
    })
    .await
    .map_err(|e| format!("隧道操作失败: {e}"))?;
    drop(guard);
    result
}

fn set_named_bindings(
    app: &AppHandle,
    ids: Vec<String>,
    enabled: bool,
    protocol: Option<String>,
    rows: Vec<crate::db_commands::SqlRow>,
    request_id: &str,
) -> Result<NamedBindingResult, String> {
    let state = app.state::<CloudflaredState>();
    let _operation = state
        .named_operations
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut changes: BTreeMap<String, NamedChange> = BTreeMap::new();
    let mut failed = Vec::new();
    if enabled {
        // Identify remote aliases by UUID, including tokens regenerated for the same tunnel.
        let mut saved_tunnel_members = HashMap::<String, usize>::new();
        let mut prepared = HashMap::new();
        let mut local_sources = HashMap::new();
        for row in &rows {
            let Some(id) = row.columns.get("id").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let path = row
                .columns
                .get("config_path")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim();
            let mode = row
                .columns
                .get("auth_mode")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let source = if !path.is_empty() && (mode == "config" || mode.is_empty()) {
                local_sources
                    .entry(path)
                    .or_insert_with(|| read_named_source(row))
                    .clone()
            } else {
                read_named_source(row)
            };
            if let Ok(source) = &source {
                *saved_tunnel_members
                    .entry(source.tunnel_id.clone())
                    .or_default() += 1;
            }
            prepared.insert(id.to_string(), (row, source));
        }
        let sessions = &mut *state.sessions.lock().unwrap_or_else(|e| e.into_inner());
        reap_exited(sessions);
        for id in &ids {
            let result = (|| {
                let (row, source) = prepared.get(id).ok_or("绑定已不存在")?;
                let source = source.as_ref().map_err(Clone::clone)?;
                if source.path.is_none() && saved_tunnel_members[&source.tunnel_id] > 1 {
                    return Err("同一远程隧道的多个域名由 Cloudflare 统一管理。请为此域名绑定独立隧道的 Token，或使用本地配置文件。".into());
                }
                let value = |key| {
                    row.columns
                        .get(key)
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                };
                let host = normalize_hostname(value("hostname"))?;
                let rules = if source.path.is_some() {
                    rules_for_host(&source.config, &host)?
                } else {
                    Vec::new()
                };
                let routes = sessions
                    .get(&format!("named:{}", source.tunnel_id))
                    .and_then(|session| session.named.as_ref());
                if let Some(named) = routes {
                    if named.source.path != source.path {
                        return Err(
                            "同一隧道已使用另一份配置运行，请为这些域名绑定同一份本地配置文件。"
                                .into(),
                        );
                    }
                    if named.routes.contains_key(id) {
                        return Ok(());
                    }
                }
                let change =
                    changes
                        .entry(source.tunnel_id.clone())
                        .or_insert_with(|| NamedChange {
                            source: source.clone(),
                            routes: routes.map(|named| named.routes.clone()).unwrap_or_default(),
                            ids: Vec::new(),
                        });
                if change.source.path != source.path {
                    return Err("同一隧道的域名需要使用同一份本地配置文件。".into());
                }
                change.routes.insert(
                    id.clone(),
                    NamedRoute {
                        id: id.clone(),
                        host,
                        local_url: value("local_url").to_string(),
                        rules,
                    },
                );
                change.ids.push(id.clone());
                Ok::<_, String>(())
            })();
            if let Err(error) = result {
                failed.push(NamedBindingFailure {
                    id: id.clone(),
                    error,
                });
            }
        }
    } else {
        let mut sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
        reap_exited(&mut sessions);
        for session in sessions.values() {
            let Some(named) = &session.named else {
                continue;
            };
            let mut routes = named.routes.clone();
            let removed = ids
                .iter()
                .filter(|id| routes.remove(*id).is_some())
                .cloned()
                .collect::<Vec<_>>();
            if !removed.is_empty() {
                changes.insert(
                    named.source.tunnel_id.clone(),
                    NamedChange {
                        source: named.source.clone(),
                        routes,
                        ids: removed,
                    },
                );
            }
        }
    }
    let bin = if enabled && !changes.is_empty() {
        Some(resolve_cloudflared()?.0)
    } else {
        None
    };
    let mut done = 0;
    let total = changes.len();
    let _ = app.emit(
        "cloudflared-binding-progress",
        serde_json::json!({ "requestId": request_id, "done": done, "total": total }),
    );
    for (tunnel, change) in changes {
        if state.shutting_down.load(Ordering::Relaxed)
            || crate::cancellation::is_cancelled(request_id)
        {
            break;
        }
        let affected = change.ids.clone();
        let previous_protocol = state
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&format!("named:{tunnel}"))
            .and_then(|session| session.named.as_ref())
            .map(|named| named.protocol.clone());
        let protocol = if enabled {
            protocol.clone()
        } else {
            previous_protocol.flatten()
        };
        if let Err(error) =
            apply_named_change(app, &state, change, protocol, bin.clone(), request_id)
        {
            for id in affected {
                failed.push(NamedBindingFailure {
                    id,
                    error: error.clone(),
                });
            }
        }
        done += 1;
        let _ = app.emit(
            "cloudflared-binding-progress",
            serde_json::json!({ "requestId": request_id, "done": done, "total": total }),
        );
    }
    Ok(NamedBindingResult {
        failed,
        cancelled: crate::cancellation::is_cancelled(request_id),
    })
}

#[tauri::command]
pub async fn cloudflared_stop_tunnel(app: AppHandle, id: String) -> Result<String, String> {
    let id = id.trim().to_string();
    if id.is_empty() {
        return Err("缺少隧道 ID".to_string());
    }
    tokio::task::spawn_blocking(move || {
        if id.starts_with("quick:") {
            if let Some(session) = drain_one_session(&app.state::<CloudflaredState>(), &id) {
                return Ok(format!("已停止隧道 (pid {})", kill_session(session)));
            }
            return Ok("该隧道未在运行".into());
        }
        let result = set_named_bindings(&app, vec![id], false, None, Vec::new(), "")?;
        if let Some(failure) = result.failed.into_iter().next() {
            return Err(failure.error);
        }
        Ok("已停止隧道".into())
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Remove one session from the map (lock held only for the cheap map ops);
/// the blocking kill happens on the caller's blocking thread.
fn drain_one_session(state: &CloudflaredState, id: &str) -> Option<TunnelSession> {
    let mut guard = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
    reap_exited(&mut guard);
    guard.remove(id)
}

pub fn stop_all_sessions(state: &CloudflaredState) {
    state.shutting_down.store(true, Ordering::Relaxed);
    stop_all_locked(state);
}

fn stop_all_locked(state: &CloudflaredState) {
    let _operation = state
        .named_operations
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let sessions = {
        let mut guard = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
        reap_exited(&mut guard);
        guard
            .drain()
            .map(|(_, session)| session)
            .collect::<Vec<_>>()
    };
    for session in sessions {
        let _ = kill_session(session);
    }
}

#[tauri::command]
pub async fn cloudflared_stop_all_tunnels(app: AppHandle) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        stop_all_locked(&app.state::<CloudflaredState>());
        "已停止所有隧道".to_string()
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))
}

/// 一键配置新域名：修改 config.yml 添加 ingress 规则 + 执行 route dns 创建 CNAME
#[tauri::command]
pub async fn cloudflared_setup_new_domain(
    config_path: String,
    hostname: String,
    local_url: String,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        cloudflared_setup_new_domain_sync(config_path, hostname, local_url)
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Blocking core: rewrites config.yml and runs `cloudflared tunnel route dns`, which
/// talks to Cloudflare and regularly takes seconds.
fn cloudflared_setup_new_domain_sync(
    config_path: String,
    hostname: String,
    local_url: String,
) -> Result<String, String> {
    let cfg_path = PathBuf::from(&config_path);
    if !cfg_path.is_file() {
        return Err(format!("config.yml 不存在: {}", config_path));
    }

    // 1. 读取并解析 config.yml
    let content =
        fs::read_to_string(&cfg_path).map_err(|e| format!("读取 config.yml 失败: {}", e))?;
    let mut config: serde_yaml::Value =
        serde_yaml::from_str(&content).map_err(|e| format!("解析 config.yml 失败: {}", e))?;

    // 2. 获取隧道名称
    let tunnel_name = config
        .get("tunnel")
        .and_then(|v| v.as_str())
        .ok_or("config.yml 中缺少 tunnel 字段")?
        .to_string();

    // 3. 规范化 hostname 和 local_url
    let host = normalize_hostname(&hostname)?;
    let service = normalize_local_url(&local_url)?;

    // 4. 查找并更新 ingress 数组
    let ingress = config
        .get_mut("ingress")
        .and_then(|v| v.as_sequence_mut())
        .ok_or("config.yml 中缺少 ingress 字段")?;

    // 查找是否已有该 hostname 的规则
    let mut found = false;
    for item in ingress.iter_mut() {
        if let Some(item_hostname) = item.get("hostname").and_then(|v| v.as_str()) {
            if item_hostname == host {
                // 更新已有规则的 service
                if let Some(obj) = item.as_mapping_mut() {
                    obj.insert(
                        serde_yaml::Value::from("service"),
                        serde_yaml::Value::from(service.clone()),
                    );
                }
                found = true;
                break;
            }
        }
    }

    if !found {
        // 在 catch-all（http_status:404）之前插入新规则
        let new_rule = serde_yaml::from_str::<serde_yaml::Value>(&format!(
            "hostname: {}\nservice: {}",
            host, service
        ))
        .map_err(|e| format!("构造 ingress 规则失败: {}", e))?;

        // 找到 catch-all 的位置（最后一个只有 service 没有 hostname 的条目）
        let catch_all_idx = ingress
            .iter()
            .rposition(|item| item.get("hostname").is_none() && item.get("service").is_some());

        match catch_all_idx {
            Some(idx) => ingress.insert(idx, new_rule),
            None => ingress.push(new_rule),
        }
    }

    // DNS does not depend on the local file. Run it first so a failed route
    // cannot leave config.yml rewritten or truncated.
    let (bin, _) = resolve_cloudflared()?;
    let output = hidden_cmd(&bin)
        .args(["tunnel", "route", "dns", &tunnel_name, &host])
        .output()
        .map_err(|e| format!("执行 route dns 失败: {}", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let already = route_dns_target_exists(&stdout, &stderr);

    if !(output.status.success() || already) {
        return Err(format!(
            "route dns 失败，未修改 config.yml。stdout: {}\nstderr: {}",
            stdout.trim(),
            stderr.trim()
        ));
    }

    let updated = match patch_ingress_text(&content, &host, &service) {
        Ok(text) => text,
        Err(_) => {
            serde_yaml::to_string(&config).map_err(|e| format!("序列化 config.yml 失败: {}", e))?
        }
    };
    write_config_replacing(&cfg_path, updated.as_bytes())?;

    let msg = if already {
        format!("域名 {} 路由已存在（无需重复创建）", host)
    } else {
        format!("已为 {} 创建 CNAME 路由", host)
    };
    Ok(format!(
        "✅ {}\n✅ 已更新 config.yml 添加 ingress 规则\n{}",
        msg,
        stdout.trim()
    ))
}

fn leading_ws(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// `cloudflared tunnel route dns` fails when the CNAME already exists, which is
/// the desired end state — treat it as success so re-running 一键配置 is
/// idempotent. cloudflared reports this on **stderr** with a non-zero exit.
fn route_dns_target_exists(stdout: &str, stderr: &str) -> bool {
    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    combined.contains("already configured") || combined.contains("already exists")
}

fn yaml_unquote(raw: &str) -> String {
    let s = raw.trim().trim_end_matches('\r');
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn yaml_field_in_item(item: &str, field: &str) -> Option<String> {
    let prefix = format!("{field}:");
    for line in item.lines() {
        let trimmed = line.trim().trim_start_matches("- ").trim();
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            return Some(yaml_unquote(rest));
        }
    }
    None
}

/// Insert or update an ingress rule without reserializing the whole document,
/// so comments and unrelated keys survive.
fn patch_ingress_text(content: &str, host: &str, service: &str) -> Result<String, String> {
    let mut lines: Vec<String> = content.split('\n').map(|s| s.to_string()).collect();
    let had_trailing_nl = content.ends_with('\n');
    if lines.last().is_some_and(|l| l.is_empty()) && had_trailing_nl {
        lines.pop();
    }

    let ingress_idx = lines
        .iter()
        .position(|line| {
            let trimmed = line.trim();
            !trimmed.starts_with('#') && (trimmed == "ingress:" || trimmed.starts_with("ingress:"))
        })
        .ok_or("config.yml 中缺少 ingress 字段")?;
    let ingress_indent = leading_ws(&lines[ingress_idx]).to_string();

    let mut end = lines.len();
    for (i, line) in lines.iter().enumerate().skip(ingress_idx + 1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if leading_ws(line).len() <= ingress_indent.len() {
            end = i;
            break;
        }
    }

    let mut catch_all: Option<usize> = None;
    let mut i = ingress_idx + 1;
    while i < end {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || !trimmed.starts_with('-') {
            i += 1;
            continue;
        }
        let item_start = i;
        let item_indent_len = leading_ws(&lines[i]).len();
        let mut item_end = i + 1;
        while item_end < end {
            let next = lines[item_end].trim();
            if next.is_empty() || next.starts_with('#') {
                item_end += 1;
                continue;
            }
            if leading_ws(&lines[item_end]).len() <= item_indent_len {
                break;
            }
            item_end += 1;
        }
        let item = lines[item_start..item_end].join("\n");
        let item_host = yaml_field_in_item(&item, "hostname");
        if item_host.as_deref() == Some(host) {
            if let Some(rel) = lines[item_start..item_end].iter().position(|line| {
                line.trim()
                    .trim_start_matches("- ")
                    .trim()
                    .starts_with("service:")
            }) {
                let abs = item_start + rel;
                let indent = leading_ws(&lines[abs]).to_string();
                lines[abs] = format!("{indent}service: {service}");
            } else {
                let indent = format!("{}  ", leading_ws(&lines[item_start]));
                lines.insert(item_end, format!("{indent}service: {service}"));
            }
            return Ok(join_yaml_lines(&lines, had_trailing_nl));
        }
        if item_host.is_none() && yaml_field_in_item(&item, "service").is_some() {
            catch_all = Some(item_start);
        }
        i = item_end;
    }

    let item_indent = format!("{ingress_indent}  ");
    let nested = format!("{item_indent}  ");
    let insert_at = catch_all.unwrap_or(end);
    lines.insert(insert_at, format!("{item_indent}- hostname: {host}"));
    lines.insert(insert_at + 1, format!("{nested}service: {service}"));
    Ok(join_yaml_lines(&lines, had_trailing_nl))
}

fn join_yaml_lines(lines: &[String], trailing_nl: bool) -> String {
    let mut text = lines.join("\n");
    if trailing_nl && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

fn write_config_replacing(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("yml.ai-workbench.tmp");
    fs::write(&tmp, bytes).map_err(|e| format!("写入临时 config.yml 失败: {}", e))?;
    let replaced = replace_file(path, &tmp);
    if replaced.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    replaced
}

fn replace_file(dest: &Path, replacement: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS, REPLACEFILE_WRITE_THROUGH,
        };
        fn wide(path: &Path) -> Vec<u16> {
            path.as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        }
        let dest_w = wide(dest);
        let repl_w = wide(replacement);
        unsafe {
            ReplaceFileW(
                PCWSTR(dest_w.as_ptr()),
                PCWSTR(repl_w.as_ptr()),
                PCWSTR::null(),
                REPLACEFILE_WRITE_THROUGH | REPLACEFILE_IGNORE_MERGE_ERRORS,
                None,
                None,
            )
            .map_err(|e| format!("写入 config.yml 失败: {e}"))?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(replacement, dest).map_err(|e| format!("写入 config.yml 失败: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        browser_command_args, explain_cloudflared_line, is_local_file_url, normalize_local_url,
        route_dns_target_exists,
    };

    #[test]
    fn runtime_ingress_enables_only_selected_hosts_and_keeps_path_rules() {
        let source: super::Yaml = serde_yaml::from_str(
            r#"
tunnel: 6ff42ae2-765d-4adf-8112-31c55c1551ef
credentials-file: credentials.json
originRequest:
  connectTimeout: 15s
ingress:
  - hostname: one.example.com
    path: /api
    service: http://localhost:8080
    originRequest:
      httpHostHeader: localhost
  - hostname: one.example.com
    service: http://localhost:3000
  - hostname: two.example.com
    service: http://localhost:4000
  - service: http://localhost:9000
"#,
        )
        .unwrap();
        let selected = super::rules_for_host(&source, "one.example.com").unwrap();
        let config = super::runtime_ingress(source.clone(), selected);
        assert_eq!(config["tunnel"], source["tunnel"]);
        assert_eq!(config["originRequest"], source["originRequest"]);
        let rules = config["ingress"].as_sequence().unwrap();
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0], source["ingress"][0]);
        assert_eq!(rules[1], source["ingress"][1]);
        assert_eq!(rules[2]["service"].as_str(), Some("http_status:404"));
        assert!(super::rules_for_host(&source, "unconfigured.example.com").is_err());
    }

    #[test]
    fn runtime_ingress_pins_wildcard_and_rejects_remote_replacement() {
        let source: super::Yaml = serde_yaml::from_str(
            "ingress: [{ hostname: '*.example.com', service: 'http://localhost:3000' }]",
        )
        .unwrap();
        let config = super::runtime_ingress(
            source.clone(),
            super::rules_for_host(&source, "one.example.com").unwrap(),
        );
        assert_eq!(
            config["ingress"][0]["hostname"].as_str(),
            Some("one.example.com")
        );
        assert!(super::rules_for_host(&source, "example.com").is_err());
        let actual = serde_json::json!({"version": -1, "config": {"ingress": [
            {"hostname": "one.example.com", "path": null, "service": "http://localhost:3000"},
            {"hostname": "", "path": null, "service": "http_status:404"},
        ]}});
        assert!(super::check_active_ingress(&actual, &config["ingress"]).is_ok());
        let mut remote = actual.clone();
        remote["version"] = 1.into();
        assert!(super::check_active_ingress(&remote, &config["ingress"]).is_err());
        let mut wrong_host = actual;
        wrong_host["config"]["ingress"][0]["hostname"] = "two.example.com".into();
        assert!(super::check_active_ingress(&wrong_host, &config["ingress"]).is_err());
    }

    #[test]
    fn remote_route_control_requires_one_domain_per_tunnel() {
        let single = serde_json::json!({"config": {"ingress": [
            {"hostname": "one.example.com", "service": "http://localhost:3000"},
            {"service": "http_status:404"}
        ]}});
        assert!(super::check_remote_ingress(&single, "one.example.com").is_ok());
        assert!(super::check_remote_ingress(&single, "two.example.com").is_err());
        let mut multiple = single;
        multiple["config"]["ingress"].as_array_mut().unwrap().insert(1,
            serde_json::json!({"hostname": "two.example.com", "service": "http://localhost:4000"}));
        assert!(super::check_remote_ingress(&multiple, "one.example.com").is_err());
    }

    #[test]
    fn removing_one_enabled_domain_preserves_the_other_rules() {
        let source: super::Yaml = serde_yaml::from_str(
            "ingress: [{ hostname: one.example.com, service: 'http://localhost:3000' }, { hostname: two.example.com, service: 'http://localhost:4000' }]"
        ).unwrap();
        let mut selected = super::rules_for_host(&source, "one.example.com").unwrap();
        selected.extend(super::rules_for_host(&source, "two.example.com").unwrap());
        let before = super::runtime_ingress(source.clone(), selected);
        assert_eq!(before["ingress"].as_sequence().unwrap().len(), 3);
        let after = super::runtime_ingress(
            source.clone(),
            super::rules_for_host(&source, "two.example.com").unwrap(),
        );
        let rules = after["ingress"].as_sequence().unwrap();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0]["hostname"].as_str(), Some("two.example.com"));
        assert_eq!(rules[1]["service"].as_str(), Some("http_status:404"));
        assert_eq!(source["ingress"].as_sequence().unwrap().len(), 2);
    }

    #[test]
    fn local_file_url_gate() {
        assert!(is_local_file_url("file:///D:/w_app/querySQL.html"));
        assert!(is_local_file_url("file://localhost/D:/w_app/querySQL.html"));
        assert!(!is_local_file_url("file://server/share/a.html"));
        assert!(!is_local_file_url("file:///"));
        assert!(!is_local_file_url("https://example.com"));
        assert!(!is_local_file_url("javascript:alert(1)"));
    }

    #[test]
    fn local_url_trailing_slash_is_stripped() {
        assert_eq!(
            normalize_local_url("http://localhost:1420/").unwrap(),
            "http://localhost:1420"
        );
        assert_eq!(
            normalize_local_url("localhost:1420").unwrap(),
            "http://localhost:1420"
        );
    }

    #[test]
    fn local_url_with_path_is_rejected() {
        assert!(normalize_local_url("http://localhost:1420/app").is_err());
    }

    #[test]
    fn browser_command_uses_the_registered_executable() {
        let (exe, args) = browser_command_args(
            r#""D:\w_app\360esx\360ChromeX\Chrome\Application\360ChromeX.exe" -- "%1""#,
            "https://platform.deepseek.com/usage?a=1&b=2",
        )
        .unwrap();
        assert_eq!(
            exe,
            r"D:\w_app\360esx\360ChromeX\Chrome\Application\360ChromeX.exe"
        );
        assert_eq!(
            args,
            vec![
                "--".to_string(),
                "https://platform.deepseek.com/usage?a=1&b=2".to_string()
            ]
        );
    }

    #[test]
    fn route_dns_existing_record_is_idempotent() {
        // cloudflared reports an existing CNAME on stderr with a non-zero exit.
        assert!(route_dns_target_exists(
            "",
            "failed to create CNAME: record already exists"
        ));
        assert!(route_dns_target_exists(
            "CNAME record already configured",
            ""
        ));
        assert!(!route_dns_target_exists(
            "",
            "failed to fetch credentials: authentication error"
        ));
    }

    #[test]
    fn explains_missing_ingress_catch_all() {
        let line = r#"ERR Couldn't start tunnel error="The last ingress rule must match all URLs (i.e. it should not have a hostname or path filter)""#;
        let hint = explain_cloudflared_line(line).expect("hint expected");
        assert!(hint.contains("http_status:404"), "got: {hint}");
    }

    #[test]
    fn explains_invalid_token() {
        let hint = explain_cloudflared_line("ERR Invalid Tunnel token provided");
        assert!(hint.is_some(), "hint expected");
        assert!(hint.unwrap().contains("Token 无效"));
    }

    #[test]
    fn explains_quick_tunnel_rate_limit() {
        for line in [
            "ERR Error unmarshaling QuickTunnel response: error code: 1015",
            r#"ERR status_code="429 Too Many Requests""#,
        ] {
            let hint = explain_cloudflared_line(line).expect("rate-limit hint expected");
            assert!(hint.contains("限流"), "got: {hint}");
            assert!(!hint.contains("Token"), "got: {hint}");
        }
        assert!(explain_cloudflared_line("INF http://localhost:1015").is_none());
        assert!(explain_cloudflared_line("INF http://localhost:429").is_none());
    }

    #[test]
    fn explains_quick_tunnel_invalid_id() {
        let hint =
            explain_cloudflared_line("failed to parse quick Tunnel ID: invalid UUID length: 0")
                .expect("quick tunnel provisioning hint expected");
        assert!(hint.contains("隧道 ID"));
    }

    #[test]
    fn regular_log_lines_get_no_hint() {
        let line = "INF Registered tunnel connection connIndex=0";
        assert!(explain_cloudflared_line(line).is_none());
    }
}
