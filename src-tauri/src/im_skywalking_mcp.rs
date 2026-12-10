//! DSH's stdio adapter for the same Rust SkyWalking tools used by native calls.
//! The only process-local state is one current turn budget; changing the scoped
//! marker resets both accounting and response cache. Missing markers never reset.
use crate::wecom_skywalking::{run_with_budget, QueryBudget};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

const FRAME_CAP: usize = 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    addr: String,
    #[serde(default)]
    header: String,
    #[serde(default)]
    tz_offset_minutes: Option<i32>,
}

struct Bridge {
    config: Config,
    marker: PathBuf,
    token: String,
    budget: QueryBudget,
}

impl Bridge {
    fn load(path: &Path) -> Result<Self, String> {
        if std::fs::metadata(path)
            .map_err(|_| "SkyWalking MCP 配置不存在")?
            .len()
            > 64 * 1024
        {
            return Err("SkyWalking MCP 配置过大".into());
        }
        let mut config: Config = serde_json::from_slice(
            &std::fs::read(path).map_err(|_| "SkyWalking MCP 配置读取失败")?,
        )
        .map_err(|_| "SkyWalking MCP 配置格式无效")?;
        crate::wecom_skywalking::graphql_endpoint(&config.addr)?;
        config.header = crate::secret_protect::unprotect_secret(&config.header)
            .map_err(|_| "SkyWalking MCP 凭据解密失败")?;
        if config
            .tz_offset_minutes
            .is_some_and(|offset| !(-720..=840).contains(&offset))
        {
            return Err("SkyWalking MCP 时区超出 UTC-12 至 UTC+14".into());
        }
        let mut marker = path.as_os_str().to_os_string();
        marker.push(".turn");
        Ok(Self {
            config,
            marker: marker.into(),
            token: String::new(),
            budget: QueryBudget::new(),
        })
    }

    fn sync_turn(&mut self) {
        // Never read a partial/empty marker as a new turn; failures retain usage.
        if std::fs::metadata(&self.marker).map_or(true, |meta| meta.len() > 4096) {
            return;
        }
        let Ok(raw) = std::fs::read_to_string(&self.marker) else {
            return;
        };
        let token = raw.trim();
        if !token.is_empty() && token != self.token {
            self.token = token.into();
            self.budget = QueryBudget::new();
        }
    }

    async fn dispatch(&mut self, message: Value) -> Option<Value> {
        let id = message.get("id").cloned().filter(|id| !id.is_null())?;
        let result = match message["method"].as_str() {
            Some("initialize") => Ok(
                json!({"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"skywalking","version":env!("CARGO_PKG_VERSION")}}),
            ),
            Some("ping") => Ok(json!({})),
            Some("tools/list") => Ok(json!({"tools":[tool_schema()]})),
            Some("tools/call") => {
                if message["params"]["name"] != "skywalking_query" {
                    Err(json!({"code":-32602,"message":"Unknown SkyWalking tool"}))
                } else {
                    let mut args = message["params"]
                        .get("arguments")
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    let text = if !args.is_object() {
                        Err("schema_error: arguments must be an object".into())
                    } else {
                        self.sync_turn();
                        // The configured OAP timezone is authoritative for this adapter.
                        if args.get("timezone_offset_minutes").is_none() {
                            if let Some(offset) = self.config.tz_offset_minutes {
                                args["timezone_offset_minutes"] = json!(offset);
                            }
                        }
                        run_with_budget(&self.config.addr, &self.config.header, &args, &self.budget)
                            .await
                    };
                    Ok(match text {
                        Ok(text) => {
                            json!({"content":[{"type":"text","text":text}],"isError":false})
                        }
                        Err(message) => {
                            json!({"content":[{"type":"text","text":message}],"isError":true})
                        }
                    })
                }
            }
            Some(_) => Err(json!({"code":-32601,"message":"Method not found"})),
            None => Err(json!({"code":-32600,"message":"Invalid request"})),
        };
        Some(match result {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err(error) => json!({"jsonrpc":"2.0","id":id,"error":error}),
        })
    }
}

fn tool_schema() -> Value {
    let string = |description: &str| json!({"type":"string","description":description});
    let number = |description: &str| json!({"type":"number","description":description});
    json!({"name":"skywalking_query","description":"Read-only SkyWalking logs, trace trees and service metrics. Search logs by service and business keywords, follow trace_id, then correlate metrics with code. Only report returned evidence.",
        "inputSchema":{"type":"object","properties":{
            "service":string("Service name"),"endpoint":string("Endpoint name"),"keyword":string("Comma-separated content keywords, combined with AND"),
            "exclude_keyword":string("Content substring to exclude"),"level":string("Log level, e.g. ERROR"),"trace_id":string("Trace ID; alone fetches the trace tree"),
            "minutes":number("Look-back minutes; logs default 240, metrics 60"),"start":string("RFC3339 start, paired with end; reuse fixed range for pagination"),"end":string("RFC3339 end"),
            "timezone_offset_minutes":number("OAP UTC offset; defaults to connector/local timezone"),"page":number("1-based log page"),"page_size":number("Logs per page, maximum 100"),
            "kind":string("logs forces logs even with trace_id; metrics or diagnose returns service metrics")}},
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":true}})
}

async fn read_frame<R: AsyncBufRead + Unpin>(input: &mut R) -> Result<Option<Vec<u8>>, String> {
    let mut frame = Vec::new();
    loop {
        let bytes = input
            .fill_buf()
            .await
            .map_err(|_| "SkyWalking MCP stdin 读取失败")?;
        if bytes.is_empty() {
            return if frame.is_empty() {
                Ok(None)
            } else {
                Err("不完整的 SkyWalking MCP 消息".into())
            };
        }
        let end = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|index| index + 1);
        let count = end.unwrap_or(bytes.len());
        if frame.len() + count > FRAME_CAP {
            return Err("SkyWalking MCP 消息超过 1MB".into());
        }
        frame.extend_from_slice(&bytes[..count]);
        input.consume(count);
        if end.is_some() {
            return Ok(Some(frame));
        }
    }
}

async fn serve<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
    path: &Path,
    mut input: R,
    mut output: W,
) -> Result<(), String> {
    let mut bridge = Bridge::load(path)?;
    while let Some(frame) = read_frame(&mut input).await? {
        let response = match serde_json::from_slice(&frame) {
            Ok(message) => bridge.dispatch(message).await,
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
            ),
        };
        if let Some(response) = response {
            let mut bytes = serde_json::to_vec(&response).map_err(|_| "SkyWalking MCP 编码失败")?;
            bytes.push(b'\n');
            output
                .write_all(&bytes)
                .await
                .map_err(|_| "SkyWalking MCP stdout 写入失败")?;
            output
                .flush()
                .await
                .map_err(|_| "SkyWalking MCP stdout 刷新失败")?;
        }
    }
    Ok(())
}

/// Invoked before GUI/singleton initialization. Stdout contains only JSON-RPC.
pub fn run_stdio_bridge(path: &Path) -> Result<(), String> {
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
            let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) }
                .map_err(|_| "SkyWalking MCP stdin 不可用")?;
            let output = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }
                .map_err(|_| "SkyWalking MCP stdout 不可用")?;
            if input.is_invalid() || output.is_invalid() {
                return Err("SkyWalking MCP 需要 stdin/stdout 管道".into());
            }
            let input = unsafe { std::fs::File::from_raw_handle(input.0) };
            let output = unsafe { std::fs::File::from_raw_handle(output.0) };
            serve(
                path,
                BufReader::new(tokio::fs::File::from_std(input)),
                tokio::fs::File::from_std(output),
            )
            .await
        }
        #[cfg(not(windows))]
        {
            serve(
                path,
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
    use tokio::io::AsyncReadExt;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new(addr: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("im-skywalking-{:x}", rand::random::<u128>()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("config.json");
            std::fs::write(
                &path,
                json!({"addr":addr,"header":"","tzOffsetMinutes":480}).to_string(),
            )
            .unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    #[tokio::test]
    async fn handshake_and_notifications_keep_stdio_json_only() {
        let fixture = Fixture::new("http://127.0.0.1:1");
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\"}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n"
        );
        let mut output = Vec::new();
        serve(&fixture.0, BufReader::new(input.as_bytes()), &mut output)
            .await
            .unwrap();
        let responses: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(responses.len(), 2);
        assert_eq!(responses[0]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(
            responses[1]["result"]["tools"][0]["name"],
            "skywalking_query"
        );
    }

    #[tokio::test]
    async fn turn_marker_preserves_24_request_budget_and_resets_only_this_bridge() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fixture = Fixture::new(&format!("http://{}", listener.local_addr().unwrap()));
        let requests = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = requests.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = [0u8; 8192];
                let _ = socket.read(&mut bytes).await.unwrap();
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let body = "{\"errors\":[{\"message\":\"fixture failure\"}]}";
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        let mut bridge = Bridge::load(&fixture.0).unwrap();
        let call = |id| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"skywalking_query","arguments":{"trace_id":"fixture"}}});
        for id in 1..=24 {
            let result = bridge.dispatch(call(id)).await.unwrap();
            assert_eq!(result["result"]["isError"], true);
            assert!(!result.to_string().contains("budget exhausted"));
        }
        assert!(bridge
            .dispatch(call(25))
            .await
            .unwrap()
            .to_string()
            .contains("budget exhausted"));
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 24);
        std::fs::write(&bridge.marker, "turn-one").unwrap();
        assert!(!bridge
            .dispatch(call(26))
            .await
            .unwrap()
            .to_string()
            .contains("budget exhausted"));
        assert_eq!(bridge.budget.used(), 1);
        std::fs::write(&bridge.marker, "").unwrap();
        bridge.sync_turn();
        assert_eq!(bridge.budget.used(), 1);
        std::fs::remove_file(&bridge.marker).unwrap();
        bridge.sync_turn();
        assert_eq!(bridge.budget.used(), 1);
        std::fs::write(&bridge.marker, "turn-two").unwrap();
        bridge.sync_turn();
        assert_eq!(bridge.budget.used(), 0);
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 25);
        server.abort();
    }
}
