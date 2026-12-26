// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    if let [_, flag, key] = args.as_slice() {
        if flag == "--im-skill-turn" {
            if ai_workbench::im_skill_runtime::run_stdio_bridge(&key.to_string_lossy()).is_err() {
                std::process::exit(1);
            }
            return;
        }
        if flag == "--docgen-readonly-mcp" {
            if ai_workbench::run_docgen_stdio_bridge(&key.to_string_lossy()).is_err() {
                std::process::exit(1);
            }
            return;
        }
    }
    if let Some(index) = args.iter().position(|arg| arg == "--wecom-business-mcp") {
        let result = args
            .get(index + 1)
            .ok_or_else(|| "缺少企微业务 MCP 配置路径".to_string())
            .and_then(|path| {
                ai_workbench::im_business_mcp::run_stdio_bridge(std::path::Path::new(path))
            });
        if let Err(error) = result {
            eprintln!("AI Workbench WeCom Business MCP: {error}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(index) = args.iter().position(|arg| arg == "--skywalking-mcp") {
        let result = args
            .get(index + 1)
            .ok_or_else(|| "缺少 SkyWalking MCP 配置路径".to_string())
            .and_then(|path| {
                ai_workbench::im_skywalking_mcp::run_stdio_bridge(std::path::Path::new(path))
            });
        if let Err(error) = result {
            eprintln!("AI Workbench SkyWalking MCP: {error}");
            std::process::exit(1);
        }
        return;
    }
    // Must precede Tauri's singleton plugin: MCP clients start their own bridge
    // processes, which must neither open a GUI nor get swallowed by that plugin.
    if std::env::args().any(|arg| arg == "--im-mcp") {
        if let Err(error) = ai_workbench::im_mcp::run_stdio_bridge() {
            eprintln!("AI Workbench MCP: {error}");
            std::process::exit(1);
        }
        return;
    }
    ai_workbench::run();
}
