//! Built-in DSH adapter for the shared WeCom business service. A signed-in bot
//! cannot supply credentials: the profile's explicit connector is sealed here.
//! Remote mutations are exposed only for an explicitly selected Full profile;
//! DSH's file sandbox alone is not evidence of approval for a business API write.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

const READ_TOOLS: &[&str] = &[
    "wecom_doc_list",
    "wecom_doc_read",
    "wecom_calendar_list",
    "wecom_sheet_list",
];
const WRITE_TOOLS: &[&str] = &[
    "wecom_doc_create",
    "wecom_calendar_create",
    "wecom_sheet_create",
    "wecom_sheet_add_row",
];
const WRITE_DENIED:&str="当前 DSH 能力方案只开放企微业务查询；业务写入需要用户在方案设置中主动选择完全权限并确认。编辑/审查档暂不支持这些远程写操作的独立审批。";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    corp_id: String,
    corp_secret: String,
    permission: String,
}
impl Config {
    fn allows(&self, name: &str) -> bool {
        READ_TOOLS.contains(&name) || (self.permission == "full" && WRITE_TOOLS.contains(&name))
    }
    fn load(path: &Path) -> Result<Self, String> {
        if std::fs::metadata(path)
            .map_err(|_| "企微业务 MCP 配置不存在")?
            .len()
            > 64 * 1024
        {
            return Err("企微业务 MCP 配置过大".into());
        }
        let sealed = std::fs::read_to_string(path).map_err(|_| "企微业务 MCP 配置读取失败")?;
        if !sealed.starts_with("enc:v1:") {
            return Err("企微业务 MCP 配置必须使用本机 DPAPI 加密".into());
        }
        let plain = crate::secret_protect::unprotect_secret(sealed.trim())
            .map_err(|_| "企微业务 MCP 配置解密失败")?;
        let mut config: Self =
            serde_json::from_str(&plain).map_err(|_| "企微业务 MCP 配置格式无效")?;
        if config.corp_id.trim().is_empty() || config.corp_secret.trim().is_empty() {
            return Err("企微业务连接器凭据不完整".into());
        }
        if config.permission != "full" {
            config.permission = "read".into();
        }
        Ok(config)
    }
    async fn dispatch(&self, message: Value) -> Option<Value> {
        let id = message.get("id").filter(|v| !v.is_null())?.clone();
        let result = match message["method"].as_str() {
            Some("initialize") => Ok(
                json!({"protocolVersion":"2024-11-05","serverInfo":{"name":"wecom-business","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}}}),
            ),
            Some("ping") => Ok(json!({})),
            Some("tools/list") => Ok(
                json!({"tools":READ_TOOLS.iter().chain(WRITE_TOOLS.iter()).filter(|name|self.allows(name)).map(|name|tool_schema(name)).collect::<Vec<_>>()}),
            ),
            Some("tools/call") => {
                let name = message["params"]["name"].as_str().unwrap_or("");
                let arguments = message["params"]
                    .get("arguments")
                    .cloned()
                    .unwrap_or(json!({}));
                let result = if !self.allows(name) {
                    Err(if WRITE_TOOLS.contains(&name) {
                        WRITE_DENIED.into()
                    } else {
                        "未知企微业务工具".into()
                    })
                } else if !arguments.is_object() {
                    Err("arguments 必须为对象".into())
                } else {
                    crate::wecom_biz::run_with_credentials(
                        &self.corp_id,
                        &self.corp_secret,
                        name,
                        &arguments,
                    )
                    .await
                };
                Ok(match result {
                    Ok(text) => {
                        json!({"content":[{"type":"text","text":text.replace(&self.corp_secret,"[credential redacted]")}],"isError":false})
                    }
                    Err(text) => {
                        json!({"content":[{"type":"text","text":text.replace(&self.corp_secret,"[credential redacted]")}],"isError":true})
                    }
                })
            }
            Some(_) => Err(json!({"code":-32601,"message":"Method not found"})),
            None => Err(json!({"code":-32600,"message":"Invalid Request"})),
        };
        Some(match result {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err(error) => json!({"jsonrpc":"2.0","id":id,"error":error}),
        })
    }
}

fn tool_schema(name: &str) -> Value {
    let string = |label: &str| json!({"type":"string","description":label});
    let (describe, properties, required) = match name {
        "wecom_doc_list" => (
            "Search accessible WeCom documents by name.",
            json!({"query":string("Name fragment; empty lists documents")}),
            vec![],
        ),
        "wecom_doc_read" => (
            "Read one accessible WeCom document.",
            json!({"docid":string("Document ID")}),
            vec!["docid"],
        ),
        "wecom_calendar_list" => ("List accessible WeCom calendars.", json!({}), vec![]),
        "wecom_sheet_list" => (
            "Search accessible WeCom smart sheets.",
            json!({"query":string("Name fragment")}),
            vec![],
        ),
        "wecom_doc_create" => (
            "Create a WeCom document. Requires an explicitly selected Full profile.",
            json!({"title":string("Document title"),"doc_type":{"type":"integer","enum":[1,2,3,10]}}),
            vec!["title"],
        ),
        "wecom_calendar_create" => (
            "Create a calendar event. Requires an explicitly selected Full profile.",
            json!({"calendar_id":string("Calendar ID"),"title":string("Event title"),"start":{"type":"integer"},"end":{"type":"integer"},"attendees":string("Comma-separated user IDs")}),
            vec!["calendar_id", "title", "start", "end"],
        ),
        "wecom_sheet_create" => (
            "Create a WeCom smart sheet. Requires an explicitly selected Full profile.",
            json!({"title":string("Sheet title")}),
            vec!["title"],
        ),
        _ => (
            "Append rows to a smart sheet. Requires an explicitly selected Full profile.",
            json!({"sheet_id":string("Smart sheet document ID"),"fields":string("JSON array of row objects")}),
            vec!["sheet_id", "fields"],
        ),
    };
    json!({"name":name,"description":describe,"inputSchema":{"type":"object","properties":properties,"required":required},"annotations":{"readOnlyHint":READ_TOOLS.contains(&name),"destructiveHint":false,"openWorldHint":true}})
}

pub(crate) fn ensure_spec(
    dir: &Path,
    executable: &Path,
    corp_id: &str,
    corp_secret: &str,
    permission: &str,
) -> Result<Option<crate::mcp::McpServerSpec>, String> {
    if corp_id.trim().is_empty() || corp_secret.trim().is_empty() {
        return Ok(None);
    }
    let secret = crate::secret_protect::unprotect_secret(corp_secret)?;
    let config = Config {
        corp_id: corp_id.trim().into(),
        corp_secret: secret,
        permission: if permission.trim().eq_ignore_ascii_case("full") {
            "full"
        } else {
            "read"
        }
        .into(),
    };
    let plain = serde_json::to_string(&config).map_err(|e| e.to_string())?;
    let fingerprint = format!("{:x}", Sha256::digest(plain.as_bytes()));
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("wecom-business-{}.dpapi", &fingerprint[..32]));
    if !path.exists() {
        std::fs::write(&path, crate::secret_protect::protect_secret(&plain)?)
            .map_err(|e| e.to_string())?;
    }
    Ok(Some(crate::mcp::McpServerSpec {
        name: "wecom-business".into(),
        command: executable.to_string_lossy().into_owned(),
        args: format!("--wecom-business-mcp \"{}\"", path.display()),
    }))
}

async fn frame<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<Option<Vec<u8>>, String> {
    let mut out = Vec::new();
    loop {
        let bytes = reader
            .fill_buf()
            .await
            .map_err(|_| "企微业务 MCP 输入读取失败")?;
        if bytes.is_empty() {
            return if out.is_empty() {
                Ok(None)
            } else {
                Err("不完整的 MCP 消息".into())
            };
        }
        let end = bytes.iter().position(|b| *b == b'\n').map(|n| n + 1);
        let count = end.unwrap_or(bytes.len());
        if out.len() + count > 1024 * 1024 {
            return Err("MCP 消息超过1MB".into());
        }
        out.extend_from_slice(&bytes[..count]);
        reader.consume(count);
        if end.is_some() {
            return Ok(Some(out));
        }
    }
}
async fn serve<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
    config: &Config,
    mut input: R,
    mut output: W,
) -> Result<(), String> {
    while let Some(bytes) = frame(&mut input).await? {
        let response = match serde_json::from_slice(&bytes) {
            Ok(message) => config.dispatch(message).await,
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
            ),
        };
        if let Some(response) = response {
            let mut bytes = serde_json::to_vec(&response).map_err(|_| "MCP 编码失败")?;
            bytes.push(b'\n');
            output
                .write_all(&bytes)
                .await
                .map_err(|_| "MCP 输出写入失败")?;
            output.flush().await.map_err(|_| "MCP 输出刷新失败")?;
        }
    }
    Ok(())
}
pub fn run_stdio_bridge(path: &Path) -> Result<(), String> {
    let config = Config::load(path)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        #[cfg(windows)]
        {
            use std::os::windows::io::FromRawHandle;
            use windows::Win32::System::Console::{
                GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
            };
            let input =
                unsafe { GetStdHandle(STD_INPUT_HANDLE) }.map_err(|_| "MCP stdin 不可用")?;
            let output =
                unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }.map_err(|_| "MCP stdout 不可用")?;
            if input.is_invalid() || output.is_invalid() {
                return Err("MCP 需要 stdin/stdout 管道".into());
            }
            let input = unsafe { std::fs::File::from_raw_handle(input.0) };
            let output = unsafe { std::fs::File::from_raw_handle(output.0) };
            serve(
                &config,
                BufReader::new(tokio::fs::File::from_std(input)),
                tokio::fs::File::from_std(output),
            )
            .await
        }
        #[cfg(not(windows))]
        {
            serve(
                &config,
                BufReader::new(tokio::io::stdin()),
                tokio::io::stdout(),
            )
            .await
        }
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn config(permission: &str) -> Config {
        Config {
            corp_id: "fixture-corp".into(),
            corp_secret: "fixture-secret".into(),
            permission: permission.into(),
        }
    }
    #[tokio::test]
    async fn writes_are_denied_before_network_for_every_non_full_tier() {
        for tier in ["read", "workspace", "review", "unknown", "FULL", ""] {
            let config = config(tier);
            let list = config
                .dispatch(json!({"id":1,"method":"tools/list"}))
                .await
                .unwrap();
            assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 4);
            let denied=config.dispatch(json!({"id":2,"method":"tools/call","params":{"name":"wecom_doc_create","arguments":{"title":"do not send"}}})).await.unwrap();
            assert_eq!(denied["result"]["isError"], true);
            assert!(denied["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("完全权限"));
        }
        let full = config("full")
            .dispatch(json!({"id":3,"method":"tools/list"}))
            .await
            .unwrap();
        assert_eq!(full["result"]["tools"].as_array().unwrap().len(), 8);
    }
    #[test]
    fn config_is_entirely_sealed_and_fingerprints_scope() {
        let dir = std::env::temp_dir().join(format!("aw-im-biz-{:x}", rand::random::<u128>()));
        let exe = Path::new("C:/fixture/ai_workbench.exe");
        let read = ensure_spec(&dir, exe, "corp", "secret", "mystery")
            .unwrap()
            .unwrap();
        let full = ensure_spec(&dir, exe, "corp", "secret", "full")
            .unwrap()
            .unwrap();
        assert_ne!(read.args, full.args);
        assert!(!read.args.contains("secret"));
        let path = PathBuf::from(&crate::mcp::split_args(&read.args)[1]);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.starts_with("enc:v1:") && !raw.contains("corp"));
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.permission, "read");
        assert_eq!(loaded.corp_secret, "secret");
        std::fs::write(
            &path,
            "{\"corpId\":\"corp\",\"corpSecret\":\"secret\",\"permission\":\"full\"}",
        )
        .unwrap();
        assert!(Config::load(&path).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
    #[tokio::test]
    async fn stdio_handshake_and_rejected_write_are_jsonrpc_without_gui() {
        use tokio::io::AsyncReadExt;
        let config = config("read");
        let input=b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\"}\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"wecom_sheet_create\",\"arguments\":{\"title\":\"no write\"}}}\n";
        let (server, mut client) = tokio::io::duplex(16_384);
        serve(&config, &input[..], server).await.unwrap();
        let mut raw = String::new();
        client.read_to_string(&mut raw).await.unwrap();
        let messages = raw
            .lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(messages.len(), 2);
        assert_eq!(
            messages[0]["result"]["serverInfo"]["name"],
            "wecom-business"
        );
        assert_eq!(messages[1]["result"]["isError"], true);
    }
}
