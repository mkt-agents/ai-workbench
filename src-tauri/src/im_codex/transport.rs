//! One native CLI process per request. Each side allocates its own JSON-RPC IDs.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

use super::{PROTOCOL, REJECTED};

const MAX_FRAME: usize = 4 * 1024 * 1024;
const MAX_EARLY_EVENTS: usize = 128;

fn app_bundle(path: &Path) -> bool {
    let parts: Vec<_> = path
        .components()
        .map(|p| p.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    parts
        .iter()
        .any(|part| part == "windowsapps" || part.starts_with("openai.codex_"))
        || parts.windows(2).any(|p| {
            (p[0] == "app" && p[1] == "resources") || (p[0] == "openai" && p[1] == "codex")
        })
}

// A desktop install can put its Electron Codex.exe in a custom PATH directory.
// Detect a console PE before launching it, including when the location is unfamiliar.
fn console_binary(path: &Path) -> std::io::Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)?;
    if &dos[..2] != b"MZ" {
        return Ok(false);
    }
    let pe_offset = u32::from_le_bytes(dos[60..64].try_into().unwrap()) as u64;
    file.seek(SeekFrom::Start(pe_offset))?;
    let mut header = [0u8; 94]; // 24-byte PE/COFF header + optional header through Subsystem
    file.read_exact(&mut header)?;
    Ok(&header[..4] == b"PE\0\0"
        && matches!(u16::from_le_bytes([header[24], header[25]]), 0x10b | 0x20b)
        && u16::from_le_bytes([header[92], header[93]]) == 3) // IMAGE_SUBSYSTEM_WINDOWS_CUI
}

pub(super) fn native_cli() -> Result<PathBuf, String> {
    let mut dirs: Vec<PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(roaming) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(roaming).join("npm"));
    }
    let (pkg, target) = if cfg!(target_arch = "aarch64") {
        ("codex-win32-arm64", "aarch64-pc-windows-msvc")
    } else {
        ("codex-win32-x64", "x86_64-pc-windows-msvc")
    };
    for dir in dirs
        .into_iter()
        .filter(|p| p.is_absolute() && !app_bundle(p))
    {
        let scope = dir.join("node_modules/@openai");
        let wrapper = scope.join("codex");
        let vendors = [
            wrapper
                .join("node_modules/@openai")
                .join(pkg)
                .join("vendor"),
            scope.join(pkg).join("vendor"),
            wrapper.join("vendor"),
        ];
        let npm = vendors.into_iter().flat_map(|v| {
            [
                v.join(target).join("bin/codex.exe"),
                v.join(target).join("codex/codex.exe"),
            ]
        });
        for exe in npm.chain(std::iter::once(dir.join("codex.exe"))) {
            if exe.is_file() {
                if let Ok(real) = exe.canonicalize() {
                    if !app_bundle(&real) && console_binary(&real).unwrap_or(false) {
                        return Ok(real);
                    }
                }
            }
        }
    }
    Err("CODEX_CLI_MISSING: 请安装独立 Codex CLI 并将其加入 PATH".into())
}

pub(super) struct Rpc {
    pub(super) child: Option<Child>,
    reader: BufReader<Box<dyn AsyncRead + Unpin + Send>>,
    writer: Box<dyn AsyncWrite + Unpin + Send>,
    next_id: u64,
    pub early: std::collections::VecDeque<Value>,
    pub pending_reply: Option<(Value, Value)>,
}

impl Rpc {
    pub fn open() -> Result<Self, String> {
        let mut cmd = Command::new(native_cli()?);
        cmd.args(["app-server", "--listen", "stdio://"])
            .current_dir(std::env::temp_dir())
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd
            .spawn()
            .map_err(|_| "CODEX_CLI_START: 无法启动独立 Codex CLI")?;
        let out = child.stdout.take().ok_or(PROTOCOL)?;
        let input = child.stdin.take().ok_or(PROTOCOL)?;
        Ok(Self::new(out, input, Some(child)))
    }

    pub(super) fn new(
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
        child: Option<Child>,
    ) -> Self {
        Self {
            child,
            reader: BufReader::new(Box::new(reader)),
            writer: Box::new(writer),
            next_id: 1,
            early: Default::default(),
            pending_reply: None,
        }
    }

    pub async fn send(&mut self, v: Value) -> Result<(), String> {
        let mut buf = serde_json::to_vec(&v).map_err(|_| PROTOCOL)?;
        if buf.len() > MAX_FRAME {
            return Err(PROTOCOL.into());
        }
        buf.push(b'\n');
        self.writer.write_all(&buf).await.map_err(|_| PROTOCOL)?;
        self.writer.flush().await.map_err(|_| PROTOCOL.into())
    }

    pub async fn recv(&mut self) -> Result<Value, String> {
        let mut frame = Vec::new();
        loop {
            let buf = self.reader.fill_buf().await.map_err(|_| PROTOCOL)?;
            if buf.is_empty() {
                return Err("CODEX_PROTOCOL: Codex CLI 已关闭连接".into());
            }
            let end = buf.iter().position(|&b| b == b'\n');
            let data = &buf[..end.unwrap_or(buf.len())];
            if frame.len() + data.len() > MAX_FRAME {
                return Err(PROTOCOL.into());
            }
            frame.extend_from_slice(data);
            let n = data.len() + usize::from(end.is_some());
            self.reader.consume(n);
            if end.is_some() {
                let v: Value = serde_json::from_slice(&frame).map_err(|_| PROTOCOL)?;
                return if v.is_object() {
                    Ok(v)
                } else {
                    Err(PROTOCOL.into())
                };
            }
        }
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Result<u64, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        Ok(id)
    }

    pub async fn reject(&mut self, id: &Value) -> Result<(), String> {
        self.reject_with_message(id, REJECTED).await
    }

    pub async fn reject_with_message(&mut self, id: &Value, message: &str) -> Result<(), String> {
        self.send(json!({"id":id,"error":{"code":-32601,"message":message}}))
            .await
    }

    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.request(method, params).await?;
        let mut bytes = 0;
        loop {
            let msg = self.recv().await?;
            if msg.get("method").is_some() {
                // These notifications can echo the entire inline image. The IM
                // adapter only consumes agent messages, tool requests and turn status.
                if msg.get("id").is_none()
                    && matches!(
                        msg["method"].as_str(),
                        Some("item/started" | "item/completed")
                    )
                    && msg["params"]["item"]["type"] == "userMessage"
                {
                    continue;
                }
                // A tool request or final item can race the turn/start response.
                // Resolve both scope IDs before processing it.
                if method == "turn/start" {
                    bytes += msg.to_string().len();
                    if bytes > MAX_FRAME || self.early.len() >= MAX_EARLY_EVENTS {
                        return Err(PROTOCOL.into());
                    }
                    self.early.push_back(msg);
                } else if let Some(id) = msg.get("id") {
                    self.reject(id).await?;
                }
            } else if msg["id"].as_u64() == Some(id) {
                if let Some(error) = msg.get("error") {
                    return Err(super::rpc_error(method, error));
                }
                return msg.get("result").cloned().ok_or_else(|| PROTOCOL.into());
            }
        }
    }
}
