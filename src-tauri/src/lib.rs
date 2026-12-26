#![recursion_limit = "256"]

mod agent;
mod agent_budget;
mod agent_compaction;
mod agent_computer;
mod agent_context;
mod agent_docs;
mod agent_freshness;
mod agent_fs;
mod agent_git;
mod agent_hooks;
mod agent_lsp;
mod agent_memory;
mod agent_ocr;
mod agent_policy;
mod agent_proc;
mod agent_protocol;
mod agent_session_log;
mod agent_stream;
mod agent_symbols;
mod agent_table;
mod agent_task;
mod agent_thinking;
mod agent_tools;
mod agent_transcript;
mod agent_undo;
mod agent_verify;
mod agent_web;
mod ai_commands;
mod capability_commands;
mod skill_packages;
pub mod cursor;
mod db_commands;
mod dsh_workspace_sync;
mod git_commands;
mod git_merge;
mod hosts_commands;
pub mod im_business_mcp;
mod im_codex;
mod im_codex_files;
mod im_config;
mod im_connector_route;
pub mod im_mcp;
mod im_profile_commands;
mod im_runtime;
mod im_services;
mod im_b1;
mod b1_desktop;
pub mod im_skill_runtime;
mod skill_sandbox;
pub mod im_skywalking_mcp;
mod im_workspace;
mod mcp;
mod model_budget;
mod model_capability;
mod plugin_commands;
mod reverse_doc;
mod reverse_doc_batch;
mod reverse_doc_domain;
mod reverse_doc_files;
mod reverse_doc_git;
mod reverse_doc_model;
mod reverse_doc_notice;
mod site_icon;
mod tianji_api;
mod wecom_admission;
mod wecom_answer;
mod wecom_biz;
mod wecom_bot_lease;
mod wecom_channel;
mod wecom_channel_config;
mod wecom_cross_query;
mod wecom_decision_evidence;
mod wecom_diagnostic_commands;
mod wecom_diagnostics;
mod wecom_doc_search;
mod wecom_docgen;
mod wecom_dsh;
mod wecom_dsh_profile;
mod wecom_evidence_store;
mod wecom_flowchart;
mod wecom_format;
mod wecom_intent;
mod wecom_investigation;
mod wecom_investigation_plan;
mod wecom_investigation_query;
mod wecom_log;
mod wecom_media;
mod wecom_natural_query;
mod wecom_orchestrator;
mod wecom_performance;
mod wecom_policy;
mod wecom_progress;
mod wecom_proto;
mod wecom_qr;
mod wecom_reply;
mod wecom_report;
mod wecom_sanitize;
mod wecom_session;
mod wecom_skywalking;
mod wecom_source_hints;
mod wecom_tasks;
mod wecom_ws;
mod weixin_channel;
mod weixin_feedback;
mod weixin_ilink;
mod weixin_qr;
pub use mcp::run_docgen_stdio_bridge;
mod agent_sys;
mod app_launcher_commands;
pub mod cancellation;
mod cancellation_commands;
mod change_report;
mod claude_quota;
mod cloudflared_commands;
pub mod codebuddy;
mod codex_quota;
pub mod config;
mod cursor_quota;
mod custom_quota;
mod daily_schedule;
mod deepseek_quota;
mod desktop_embed;
mod dsh_commands;
mod dsh_workspace_registry;
mod grok_bot_quota;
mod harness_config;
mod longcat_quota;
mod mimo_quota;
mod pet_pack_commands;
mod port_commands;
mod qoder_quota;
mod quota_accounts;
mod report_commands;
mod report_history;
mod runtime_commands;
mod secret_protect;
pub mod tool_commands;
mod trae_quota;
mod tray;
mod update_commands;
mod wb_capture;
mod wb_checkin;
mod wb_commands;
mod work_todo_migrate;
mod work_todo_reminder;
mod zcode_quota;

pub use config::*;

use rusqlite::Connection;
use std::collections::HashMap;
use std::fs;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::webview::PageLoadEvent;
use tauri::Manager;

/// Main window starts `visible: false` so WebView2 never flashes an empty
/// dark frame before `#boot-splash` paints. Revealed once on first page load
/// (with a timeout fallback so a hung navigate cannot leave the process
/// running with no window).
static MAIN_WINDOW_REVEALED: AtomicBool = AtomicBool::new(false);

fn reveal_main_window_once(window: &tauri::Window) {
    if !MAIN_WINDOW_REVEALED.swap(true, Ordering::SeqCst) {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub struct DbState {
    // Arc so commands can hand the lock itself to spawn_blocking (rusqlite's
    // Connection is Send); a bare Mutex cannot be borrowed by 'static tasks.
    pub conn: std::sync::Arc<Mutex<Connection>>,
}

#[derive(Clone, serde::Serialize)]
pub struct DshInstance {
    pub pid: u32,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_url: Option<String>,
    /// Plain GET returned 401 and the owned process hasn't supplied its login URL yet.
    pub waiting_for_login: bool,
    #[serde(skip)]
    pending_auth: Option<std::sync::Arc<Mutex<std::sync::mpsc::Receiver<String>>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_patch_warning: Option<String>,
}

pub struct DshState {
    pub instances: Mutex<Vec<DshInstance>>,
    /// Owned OS children keyed by listen port. Stop kills these directly so we
    /// are not solely dependent on netstat → taskkill after the Child is dropped.
    pub children: Mutex<HashMap<u16, Child>>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        // Show the main window only after index.html (inline boot splash) has
        // loaded — avoids the empty WebView2 black frame before React mounts.
        .on_page_load(|webview, payload| {
            if webview.label() != "main" {
                return;
            }
            if !matches!(payload.event(), PageLoadEvent::Finished) {
                return;
            }
            reveal_main_window_once(&webview.window());
        });
    // Must be the FIRST plugin. A second instance would otherwise create a
    // second WebView2 environment on the same user-data-dir and deadlock its
    // UI thread (window shows "(Not Responding)" while the first instance
    // keeps running). single-instance forwards the launch to the running
    // app and exits the new process before any webview is created.
    //
    // Skipped in dev so the installed app and `tauri dev` can run side by side
    // for debugging — they share the same identifier, which would otherwise
    // make them mutually exclusive.
    #[cfg(all(desktop, not(debug_assertions)))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
        // 与托盘「显示主窗口」同一条路径：plain show/focus 在被其它应用抢走
        // 前台时会静默失败（见 tray::bubble::vis）。
        tray::bubble::show_main_window(app);
    }));
    builder
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .manage(DbState { conn: std::sync::Arc::new(Mutex::new(Connection::open_in_memory().expect("failed to create in-memory placeholder"))) })
        .manage(reverse_doc::Runtime::default())
        .manage(DshState {
            instances: Mutex::new(Vec::new()),
            children: Mutex::new(HashMap::new()),
        })
        .manage(cloudflared_commands::CloudflaredState::default())
        .manage(tray::TrayTunnelUrls::default())
        .manage(wecom_channel::init_state())
        .manage(weixin_channel::init_state())
        .manage(im_runtime::ImRuntimeState::new())
        .setup(|app| {
            let data_dir = app.path().app_data_dir().expect("failed to get app data dir");
            // Windows resolves the roaming known folder independently of APPDATA.
            #[cfg(debug_assertions)]
            let data_dir = if app.config().identifier == "com.ai-workbench.checkpoint-test" {
                std::env::var_os("AI_WORKBENCH_CHECKPOINT_TEST_DATA_DIR")
                    .map(std::path::PathBuf::from)
                    .unwrap_or(data_dir)
            } else {
                data_dir
            };
            fs::create_dir_all(&data_dir).expect("failed to create app data dir");
            let db_path = data_dir.join("ai-workbench.db");

            // Dev-instance marker: a window launched from the project
            // (cargo tauri dev / debug build) gets a [DEV] title suffix so it
            // is distinguishable from an installed package in the taskbar and
            // alt-tab. Compiled out in release builds — packaged installs
            // keep the plain "AI Workbench" title.
            if cfg!(debug_assertions) {
                if let Some(main) = tray::bubble::main_window(app.handle()) {
                    let _ = main.set_title("AI Workbench [DEV]");
                }
            }

            // Safety net: if page-load never finishes (bad Vite URL, hung
            // navigate), still reveal the main window so the process is not
            // invisible with only a tray icon.
            {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(3000));
                    if MAIN_WINDOW_REVEALED.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Some(main) = tray::bubble::main_window(&handle) {
                        if !MAIN_WINDOW_REVEALED.swap(true, Ordering::SeqCst) {
                            eprintln!("[boot] main window reveal timed out; forcing show");
                            let _ = main.show();
                            let _ = main.set_focus();
                        }
                    }
                });
            }

            let conn = Connection::open(&db_path).expect("failed to open sqlite db");
            if let Err(e) = db_commands::migrate_renamed_tables(&conn) {
                eprintln!("[db] table rename migration failed: {e}");
            }

            conn.execute_batch(r#"
                /* 设置的 SQLite 副本：localStorage 仍是主存，这份用于重装 / 清缓存后回填。
                   一行 = settings 的一个键（value 存 JSON 文本），按键增量写入。 */
                CREATE TABLE IF NOT EXISTS app_settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS git_accounts (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    email TEXT NOT NULL,
                    color TEXT NOT NULL,
                    note TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS git_repo_configs (
                    path TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    user_name TEXT NOT NULL,
                    email TEXT NOT NULL,
                    account_id TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS git_host_configs (
                    id TEXT PRIMARY KEY,
                    host TEXT NOT NULL,
                    account_id TEXT NOT NULL,
                    note TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS host_profiles (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    content TEXT NOT NULL,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS web_plugins (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    url TEXT NOT NULL,
                    local_path TEXT,
                    downloaded_at TEXT,
                    added_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS user_scripts (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    description TEXT NOT NULL DEFAULT '',
                    match_pattern TEXT NOT NULL DEFAULT '<all_urls>',
                    match_patterns TEXT NOT NULL DEFAULT '["<all_urls>"]',
                    code TEXT NOT NULL DEFAULT '',
                    enabled INTEGER NOT NULL DEFAULT 1,
                    source_url TEXT,
                    preset_id TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS script_templates (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    description TEXT NOT NULL DEFAULT '',
                    match_patterns TEXT NOT NULL DEFAULT '["<all_urls>"]',
                    code TEXT NOT NULL DEFAULT '',
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS plugin_states (
                    plugin_id TEXT PRIMARY KEY,
                    enabled INTEGER NOT NULL,
                    config TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS recent_projects (
                    id INTEGER PRIMARY KEY,
                    path TEXT NOT NULL,
                    name TEXT,
                    last_opened_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS git_workspaces (
                    id INTEGER PRIMARY KEY,
                    path TEXT NOT NULL UNIQUE,
                    name TEXT NOT NULL,
                    created_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS cursor_accounts (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    email TEXT NOT NULL,
                    color TEXT NOT NULL,
                    backup_path TEXT NOT NULL,
                    git_user_name TEXT,
                    git_email TEXT,
                    password TEXT,
                    notes TEXT,
                    is_logged_in INTEGER DEFAULT 0,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS ai_models (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    provider TEXT NOT NULL,
                    api_key TEXT NOT NULL,
                    base_url TEXT NOT NULL,
                    model TEXT NOT NULL,
                    auth_type TEXT DEFAULT 'api',
                    temperature REAL DEFAULT 0.7,
                    max_tokens INTEGER DEFAULT 4096,
                    output_budget_mode TEXT DEFAULT 'manual',
                    capability_cache TEXT,
                    is_default INTEGER DEFAULT 0,
                    last_test_ok INTEGER,
                    last_test_at TEXT,
                    last_test_msg TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS cloudflared_profiles (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    hostname TEXT NOT NULL,
                    local_url TEXT NOT NULL,
                    token TEXT,
                    auth_mode TEXT DEFAULT 'token',
                    config_path TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS snippets (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    content TEXT NOT NULL,
                    tags TEXT NOT NULL DEFAULT '',
                    params TEXT NOT NULL DEFAULT '',
                    use_count INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    kind TEXT NOT NULL DEFAULT 'text',
                    scenario TEXT,
                    task_bind TEXT
                );
                CREATE TABLE IF NOT EXISTS web_plugin_history (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    plugin_id TEXT NOT NULL,
                    url TEXT NOT NULL,
                    name TEXT NOT NULL,
                    opened_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS ai_hub_sessions (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    task TEXT NOT NULL DEFAULT 'none',
                    turns TEXT NOT NULL DEFAULT '[]',
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS json_tool_history (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    input TEXT NOT NULL,
                    output TEXT NOT NULL,
                    path TEXT NOT NULL DEFAULT '',
                    ok INTEGER NOT NULL DEFAULT 1,
                    nodes INTEGER NOT NULL DEFAULT 0,
                    chars INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS drafts (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL DEFAULT '',
                    content TEXT NOT NULL,
                    pinned INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                -- MCP 服务：一个服务一条命令，工具由服务自己报（见 mcp.rs）
                CREATE TABLE IF NOT EXISTS mcp_servers (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    command TEXT NOT NULL,
                    args TEXT NOT NULL DEFAULT '',
                    enabled INTEGER NOT NULL DEFAULT 1,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
            "#).expect("failed to init schema");

            // The AI history is the one report-related thing that is persisted;
            // its schema lives next to its own code (see report_history.rs).
            wecom_tasks::ensure_schema(&conn).expect("failed to init shared WeCom task schema");
            im_workspace::init(&conn).expect("failed to init IM platform schema");
            report_history::ensure_schema(&conn).expect("failed to init report history schema");
            codebuddy::ensure_schema(&conn).expect("failed to init workbuddy schema");
            codex_quota::ensure_schema(&conn).expect("failed to init codex account schema");
            quota_accounts::ensure_schema(&conn).expect("failed to init quota account schema");
            quota_accounts::ensure_kv_schema(&conn).expect("failed to init app kv schema");
            qoder_quota::ensure_schema(&conn).expect("failed to init qoder settings schema");
            trae_quota::ensure_schema(&conn).expect("failed to init trae settings schema");
            work_todo_migrate::ensure_schema(&conn).expect("failed to init work todo schema");
            work_todo_migrate::migrate_drafts_if_needed(&conn)
                .expect("failed to migrate drafts to work tasks");
            work_todo_migrate::migrate_logs_into_tasks_if_needed(&conn)
                .expect("failed to merge work daily logs into tasks");

            // The automated-testing feature was removed; drop the tables it used
            // to own so a stale DB from an older build does not linger. Idempotent.
            conn.execute_batch(
                "DROP TABLE IF EXISTS vuln_findings;
                 DROP TABLE IF EXISTS vuln_scans;
                 DROP TABLE IF EXISTS change_report_runs;
                 DROP TABLE IF EXISTS change_reports;
                 DROP TABLE IF EXISTS test_scenarios;
                 DROP TABLE IF EXISTS test_history;
                 DROP TABLE IF EXISTS test_runs;
                 DROP TABLE IF EXISTS test_projects;",
            )
            .expect("failed to drop legacy test tables");

            // 工具箱里的 HTTP 客户端已移除（含其收藏的请求与历史记录）。这里同样幂等 DROP，
            // 让旧版本留下的两张空转表不再被 schema 维护；用户自建数据无法还原，
            // 想保留历史的话删掉这一段即可。
            conn.execute_batch(
                "DROP TABLE IF EXISTS http_saved_requests;
                 DROP TABLE IF EXISTS http_history;",
            )
            .expect("failed to drop http client tables");

            let _ = conn.execute_batch("ALTER TABLE git_accounts ADD COLUMN note TEXT;");
            let _ = conn.execute_batch("ALTER TABLE cursor_accounts ADD COLUMN notes TEXT;");
            let _ = conn.execute_batch("ALTER TABLE cursor_accounts ADD COLUMN profile_dir TEXT;");
            let _ = conn.execute_batch("ALTER TABLE cursor_accounts ADD COLUMN profile_initialized INTEGER DEFAULT 0;");
            let _ = conn.execute_batch("ALTER TABLE cursor_accounts ADD COLUMN password TEXT;");
            let _ = conn.execute_batch("ALTER TABLE ai_models ADD COLUMN auth_type TEXT DEFAULT 'api';");
            let _ = conn.execute_batch("ALTER TABLE ai_models ADD COLUMN last_test_ok INTEGER;");
            let _ = conn.execute_batch("ALTER TABLE ai_models ADD COLUMN last_test_at TEXT;");
            let _ = conn.execute_batch("ALTER TABLE ai_models ADD COLUMN last_test_msg TEXT;");
            // 模型支持看图：天玑完全权限下据此提供截屏和键鼠操作
            let _ = conn.execute_batch("ALTER TABLE ai_models ADD COLUMN vision INTEGER DEFAULT 0;");
            // visionMode：auto（规则库推断）/ text / vision；旧库回填 auto，由 storage.ts 把旧 vision=1 读成 vision、其余 auto
            let _ = conn.execute_batch("ALTER TABLE ai_models ADD COLUMN vision_mode TEXT DEFAULT 'auto';");
            let _ = conn.execute_batch("ALTER TABLE ai_models ADD COLUMN context_window_tokens INTEGER;");
            db_commands::migrate_model_budget_columns(&conn)?;
            let _ = conn.execute_batch("ALTER TABLE cloudflared_profiles ADD COLUMN auth_mode TEXT DEFAULT 'token';");
            let _ = conn.execute_batch("ALTER TABLE cloudflared_profiles ADD COLUMN config_path TEXT;");
            let _ = conn.execute_batch("ALTER TABLE web_plugins ADD COLUMN \"group\" TEXT NOT NULL DEFAULT '';");
            let _ = conn.execute_batch("ALTER TABLE web_plugins ADD COLUMN tags TEXT NOT NULL DEFAULT '';");
            let _ = conn.execute_batch("ALTER TABLE web_plugins ADD COLUMN \"order\" INTEGER NOT NULL DEFAULT 0;");
            let _ = conn.execute_batch("ALTER TABLE web_plugins ADD COLUMN last_opened_at TEXT;");
            let _ = conn.execute_batch("ALTER TABLE web_plugins ADD COLUMN open_count INTEGER NOT NULL DEFAULT 0;");
            let _ = conn.execute_batch("ALTER TABLE web_plugins ADD COLUMN hotkey TEXT NOT NULL DEFAULT '';");
            let _ = conn.execute_batch("ALTER TABLE web_plugins ADD COLUMN is_preset INTEGER NOT NULL DEFAULT 0;");
            // Migrate user_scripts to support multiple match patterns (v0.1.7+)
            let _ = conn.execute_batch("ALTER TABLE user_scripts ADD COLUMN match_patterns TEXT NOT NULL DEFAULT '[\"<all_urls>\"]';");
            // user_scripts: record the origin URL for scripts imported from a URL
            let _ = conn.execute_batch("ALTER TABLE user_scripts ADD COLUMN source_url TEXT;");
            // user_scripts: built-in preset id for one-click update
            let _ = conn.execute_batch("ALTER TABLE user_scripts ADD COLUMN preset_id TEXT;");
            // Snippets: 'text' fragments vs 'prompt' (Prompt Studio custom templates)
            let _ = conn.execute_batch("ALTER TABLE snippets ADD COLUMN kind TEXT NOT NULL DEFAULT 'text';");
            let _ = conn.execute_batch("ALTER TABLE snippets ADD COLUMN scenario TEXT;");
            let _ = conn.execute_batch("ALTER TABLE snippets ADD COLUMN task_bind TEXT;");
            db_commands::migrate_snippet_library_columns(&conn)?;
            {
                agent_task::init(&conn)?;
                agent_transcript::init(&conn)?;
                agent_task::recover(&conn).map_err(|e| e.to_string())?;
                agent_task::prune_deleted_sessions(&conn)?;
                let state = app.state::<DbState>();
                let mut guard = state.conn.lock().map_err(|e| e.to_string())?;
                *guard = conn;
            }

            if let Err(error) = im_mcp::start(app.handle().clone()) {
                eprintln!("[im-mcp] local bridge unavailable: {error}");
            }

            // Cursor shared-workspace seed can copy multi-GB trees — never block
            // window creation / the UI thread on it.
            tauri::async_runtime::spawn(async move {
                let result = tokio::task::spawn_blocking(|| {
                    cursor::ensure_shared_workspace_migration()
                })
                .await;
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => eprintln!("[cursor] shared workspace migration failed: {e}"),
                    Err(e) => eprintln!("[cursor] shared workspace migration task failed: {e}"),
                }
            });

            // 每日定点任务（WB 签到 / Qoder 领积分…）共用一个 tick；须在 DbState 就绪后启动。
            daily_schedule::spawn(app.handle().clone());

            #[cfg(desktop)]
            {
                app.handle().plugin(
                    tauri_plugin_global_shortcut::Builder::new().build(),
                )?;
                if let Err(e) = tray::init_tray(app.handle()) {
                    eprintln!("[tray] init failed: {e}");
                }
                // Startup builds TWO webviews: the main window and the desktop bubble
                // (the orb has to be on screen from the beginning). The ai-hub window
                // is deliberately NOT built here — it is created on demand by the tray
                // item and the global shortcut (both go through toggle_ai_hub ->
                // ensure_ai_hub_window), which keeps a cold first launch after install
                // from initialising three WebView2 instances at once.
                //
                // NOTE: never create a webview outside setup() on a delay — neither from
                // a worker thread nor via run_on_main_thread. Creation needs the message
                // loop to pump, so doing it from a callback stalls the loop and the main
                // window freezes ("not responding").
                // Create+show bubble once; do not call ensure then visible separately
                // (ensure used to mis-detect !CONTENT_READY as stale and block the UI).
                let _ = tray::set_ai_hub_bubble_visible_inner(app.handle(), true, None, None);
                // 桌面光标 → 桌宠视线：桌宠窗只有一百来像素，指针几乎不会真的进来，
                // 没有这条后台轮询它永远不知道用户在屏幕哪儿（见 tray/gaze.rs）。
                tray::gaze::spawn_gaze_watcher(app.handle().clone());
                // Materialise the ai-hub window off the startup path: it cannot be
                // built from the toggle command (see tray::bubble::prebuild_ai_hub_window).
                tray::bubble::prebuild_ai_hub_window(app.handle());
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            git_commands::set_git_config,
            git_commands::set_repo_git_config,
            git_commands::get_repo_git_config,
            git_commands::get_git_config,
            git_commands::pick_directory,
            git_commands::git_repo_summary,
            git_commands::git_summarize_repos,
            git_commands::git_status,
            git_commands::git_stage,
            git_commands::git_unstage,
            git_commands::git_commit,
            git_commands::git_push,
            git_commands::git_pull,
            git_merge::git_merge_state,
            git_merge::git_conflict_file,
            git_merge::git_resolve_conflict,
            git_merge::git_merge_abort,
            git_commands::git_create_branch,
            git_commands::git_fetch_branch,
            git_commands::git_fetch,
            git_commands::git_publish_branch,
            git_commands::git_switch_branch,
            git_commands::git_list_branches,
            git_commands::git_current_branch,
            git_commands::git_pending_commits,
            git_commands::git_diff,
            git_commands::git_log,
            git_commands::git_log_files,
            git_commands::git_discard,
            git_commands::git_undo_last_commit,
            git_commands::git_apply_cached,
            git_commands::git_stash_push,
            git_commands::git_stash_list,
            git_commands::git_stash_pop,
            git_commands::git_stash_drop,
            git_commands::git_commit_context,
            git_commands::git_is_repo,
            git_commands::git_scan_repos,
            git_commands::git_remote_url,
            report_commands::collect_test_report,
            report_commands::collect_folder_report,
            report_commands::generate_test_report_ai,
            report_commands::regenerate_test_report_ai_section,
            report_commands::cancel_test_report_ai,
            report_history::save_report_ai_history,
            report_history::list_report_ai_history,
            report_history::delete_report_ai_history,
            wb_commands::wb_list_accounts,
            wb_commands::wb_add_account_manual,
            wb_commands::wb_update_account,
            wb_commands::wb_set_account_tag,
            wb_commands::wb_delete_account,
            wb_commands::wb_refresh_account_credential,
            wb_commands::wb_probe_account,
            wb_commands::wb_get_settings,
            wb_commands::wb_update_settings,
            wb_checkin::wb_checkin_now,
            wb_checkin::wb_checkin_status,
            cursor_quota::cursor_quota_fetch,
            grok_bot_quota::grok_bot_quota_fetch,
            codex_quota::codex_quota_fetch,
            codex_quota::codex_oauth_start,
            codex_quota::codex_oauth_cancel,
            codex_quota::codex_list_accounts,
            codex_quota::codex_delete_account,
            codex_quota::codex_set_account_tag,
            quota_accounts::cursor_oauth_start,
            quota_accounts::cursor_oauth_cancel,
            qoder_quota::qoder_oauth_start,
            qoder_quota::qoder_quota_fetch,
            qoder_quota::qoder_campaign_claim,
            qoder_quota::qoder_claim_all,
            qoder_quota::qoder_get_settings,
            qoder_quota::qoder_update_settings,
            qoder_quota::qoder_launch_app,
            quota_accounts::deepseek_add_key,
            quota_accounts::quota_accounts_list,
            quota_accounts::quota_account_delete,
            quota_accounts::quota_account_set_tag,
            quota_accounts::quota_card_order_load,
            quota_accounts::quota_card_order_save,
            deepseek_quota::deepseek_balance_fetch,
            claude_quota::claude_import_local,
            claude_quota::claude_add_token,
            claude_quota::claude_quota_fetch,
            zcode_quota::zcode_add_key,
            zcode_quota::zcode_quota_fetch,
            custom_quota::custom_add_key,
            custom_quota::custom_quota_fetch,
            mimo_quota::mimo_add_key,
            mimo_quota::mimo_quota_fetch,
            mimo_quota::mimo_set_cookie,
            mimo_quota::mimo_open_login_window,
            mimo_quota::mimo_close_login_window,
            mimo_quota::mimo_capture_login_cookies,
            mimo_quota::mimo_poll_login,
            longcat_quota::longcat_add_cookie,
            longcat_quota::longcat_set_cookie,
            longcat_quota::longcat_quota_fetch,
            longcat_quota::longcat_open_login_window,
            longcat_quota::longcat_close_login_window,
            longcat_quota::longcat_capture_login_cookies,
            longcat_quota::longcat_poll_login,
            trae_quota::trae_add_refresh_token,
            trae_quota::trae_oauth_start,
            trae_quota::trae_device_identity,
            trae_quota::trae_quota_fetch,
            trae_quota::trae_checkin_now,
            trae_quota::trae_checkin_all,
            trae_quota::trae_get_settings,
            trae_quota::trae_update_settings,
            wb_checkin::wb_quota_status,
            wb_checkin::wb_checkin_log_list,
            wb_checkin::wb_checkin_log_clear,
            wb_capture::wb_open_cb_login_window,
            wb_capture::wb_capture_cb_login_cookies,
            wb_capture::wb_read_cb_login_probe,
            wb_capture::wb_cb_login_selftest,
            wb_capture::wb_close_cb_login_window,
            hosts_commands::read_system_hosts,
            hosts_commands::is_admin,
            hosts_commands::relaunch_as_admin,
            hosts_commands::delete_host_backup,
            hosts_commands::write_system_hosts,
            hosts_commands::list_host_backups,
            hosts_commands::restore_host_backup,
            hosts_commands::backup_hosts_now,
            cloudflared_commands::open_in_browser,
            plugin_commands::navigate_browser_window,
            plugin_commands::open_browser_window_with_toolbar,
            plugin_commands::fetch_userscript_source,
            site_icon::fetch_site_icon,
            db_commands::db_load,
            db_commands::db_save,
            db_commands::settings_load,
            db_commands::settings_patch,
            cursor::inspect_cursor_backup,
            cursor::get_cursor_login_status,
            cursor::is_cursor_running,
            cursor::init_account_profile,
            cursor::finish_account_profile,
            cursor::launch_cursor,
            cursor::get_cursor_profile_dir,
            cursor::switch_cursor_account,
            cursor::delete_cursor_backup,
            cursor::get_cursor_disk_usage,
            cursor::cleanup_cursor_full_backups,
            cursor::cleanup_cursor_sealed_backups,
            cursor::read_cursor_diagnostics,
            cursor::quit_cursor,
            cursor::list_cursor_backups,
            cursor::get_cursor_orphan_profiles,
            cursor::cleanup_cursor_orphan_profiles,
            cursor::inspect_cursor_update_state,
            cursor::cleanup_cursor_update_state,
            cursor::slim_cursor_state_dbs,
            ai_commands::test_model_connection,
            ai_commands::list_provider_models,
            ai_commands::infer_model_modality,
            ai_commands::infer_model_max_output,
            ai_commands::resolve_model_budget,
            ai_commands::generate_text,
            ai_commands::generate_text_stream,
            agent::agent_run,
            agent::agent_run_task,
            agent_task::agent_task_load,
            agent_task::agent_task_interrupted,
            agent_transcript::agent_session_list,
            agent_transcript::agent_session_search,
            agent::agent_run_session,
            agent::agent_session_compact,
            agent_transcript::agent_session_page,
            agent_transcript::agent_session_edit,
            agent_transcript::agent_session_save,
            agent_transcript::agent_session_delete,
            agent::agent_decide,
            harness_config::harness_config_load,
            harness_config::harness_list_files,
            agent_freshness::workspace_fingerprint,
            agent_undo::agent_undo,
            agent_undo::agent_undo_files,
            im_workspace::im_workspace_load,
            capability_commands::capability_snapshot,
            b1_desktop::b1_desktop_binding_get,
            b1_desktop::b1_desktop_binding_save,
            capability_commands::capability_save,
            capability_commands::capability_delete,
            capability_commands::capability_check,
            capability_commands::capability_skill_package_preview,
            capability_commands::capability_skill_package_install,
            capability_commands::capability_skill_package_update,
            capability_commands::capability_skill_package_read,
            im_workspace::im_workspace_save,
            im_profile_commands::im_profile_save,
            im_profile_commands::im_profile_delete,
            im_profile_commands::im_profile_apply,
            im_services::im_skills_list,
            im_services::im_skill_save,
            im_services::im_skill_delete,
            im_services::im_task_start,
            im_services::im_task_status,
            im_services::im_task_cancel,
            im_services::im_task_respond,
            im_mcp::im_mcp_grants,
            im_mcp::im_mcp_create_grant,
            im_mcp::im_mcp_revoke_grant,
            im_mcp::im_mcp_delete_grant,
            im_mcp::im_mcp_client_config,
            im_mcp::im_mcp_status,
            im_runtime::im_runtime_apply,
            im_runtime::im_runtime_status,
            im_runtime::im_runtime_restart,
            im_runtime::im_dsh_models,
            im_runtime::im_codex_probe,
            im_runtime::im_dsh_model_capabilities,
            im_runtime::im_dsh_sync,
            im_runtime::im_pairings,
            im_runtime::im_pairing_approve,
            im_runtime::im_pairing_revoke,
            wecom_channel::wecom_channel_status,
            wecom_channel::wecom_channel_apply,
            wecom_channel::wecom_channel_restart,
            wecom_qr::wecom_qr_start,
            wecom_qr::wecom_qr_poll,
            weixin_qr::weixin_qr_start,
            weixin_qr::weixin_qr_poll,
            weixin_channel::weixin_channel_status,
            weixin_channel::weixin_channel_apply,
            weixin_channel::weixin_channel_restart,
            weixin_channel::weixin_protect_secret,
            weixin_channel::weixin_reveal_secret,
            tianji_api::tianji_api_status,
            tianji_api::tianji_api_apply,
            wecom_channel::wecom_pairing_list,
            wecom_channel::wecom_pairing_approve,
            wecom_channel::wecom_pairing_revoke,
            wecom_channel::wecom_paired_users,
            wecom_channel::wecom_protect_secret,
            wecom_channel::wecom_reveal_secret,
            wecom_channel::wecom_dsh_models,
            wecom_channel::wecom_dsh_sync,
            wecom_channel::wecom_docgen_run_now,
            wecom_channel::wecom_docgen_cancel,
            wecom_channel::wecom_docgen_test,
            wecom_channel::wecom_docgen_history,
            wecom_channel::wecom_docgen_reset_cursor,
            wecom_channel::wecom_docgen_apply,
            wecom_channel::wecom_docgen_progress,
            reverse_doc::reverse_doc_inspect,
            reverse_doc::reverse_doc_prompt_defaults,
            reverse_doc::reverse_doc_test_webhook,
            reverse_doc::reverse_doc_projects,
            reverse_doc::reverse_doc_details,
            reverse_doc::reverse_doc_preflight,
            reverse_doc::reverse_doc_schedule_preview,
            reverse_doc::reverse_doc_dsh_models,
            reverse_doc::reverse_doc_add,
            reverse_doc::reverse_doc_add_group,
            reverse_doc::reverse_doc_remove,
            reverse_doc::reverse_doc_reset_cursors,
            reverse_doc::reverse_doc_save,
            reverse_doc::reverse_doc_context,
            reverse_doc::reverse_doc_start,
            reverse_doc::reverse_doc_retry,
            reverse_doc::reverse_doc_cancel,
            reverse_doc::reverse_doc_publish,
            reverse_doc::reverse_doc_discard,
            reverse_doc::reverse_doc_diff,
            reverse_doc::reverse_doc_draft_directory,
            wecom_channel::wecom_log_tail,
            wecom_diagnostic_commands::wecom_diagnostics_query,
            wecom_diagnostic_commands::wecom_diagnostic_request,
            wecom_diagnostic_commands::wecom_diagnostic_export,
            wecom_channel::wecom_session_recent,
            wecom_diagnostic_commands::wecom_session_recent_page,
            dsh_workspace_sync::wecom_dsh_workspace_sync_status,
            dsh_workspace_sync::wecom_dsh_workspace_sync_set,
            ai_commands::detect_local_ai_endpoints,
            dsh_commands::start_dsh,
            dsh_commands::dsh_set_embed,
            dsh_commands::dsh_embed_reload,
            dsh_commands::stop_dsh,
            dsh_commands::list_dsh,
            dsh_commands::check_dsh_port,
            dsh_commands::check_dsh_http,
            dsh_commands::check_nodejs_installed,
            dsh_commands::get_dsh_version,
            dsh_commands::get_dsh_latest_version,
            dsh_commands::get_dsh_versions,
            dsh_commands::install_dsh,
            dsh_commands::update_dsh,
            dsh_commands::sync_model_to_dsh,
            cancellation_commands::cancel_request,
            tool_commands::set_auto_start,
            tool_commands::get_auto_start,
            tool_commands::system_double_click_ms,
            tool_commands::copy_to_clipboard,
            tool_commands::read_clipboard,
            tool_commands::read_clipboard_files,
            tool_commands::read_image_file,
            tool_commands::read_document_file,
            tool_commands::ocr_image_file,
            tool_commands::export_data,
            tool_commands::import_data,
            tool_commands::save_text_file,
            tool_commands::pick_text_file,
            tool_commands::pick_source_file,
            tool_commands::read_text_file,
            tray::open_ai_hub_with_text,
            tray::tray_toggle_ai_hub,
            tray::show_ai_hub,
            tray::hide_ai_hub,
            tray::set_ai_hub_pinned,
            tray::open_main,
            tray::open_main_deepseek,
            tray::open_main_tab,
            tray::set_ai_hub_bubble_visible,
            tray::set_ai_hub_bubble_position,
            tray::bubble::ai_hub_bubble_ready,
            tray::bubble::set_ai_hub_bubble_box,
            pet_pack_commands::pick_pet_images,
            pet_pack_commands::read_pet_images,
            pet_pack_commands::save_pet_pack,
            pet_pack_commands::load_pet_pack,
            pet_pack_commands::clear_pet_pack,
            runtime_commands::list_runtime_versions,
            runtime_commands::get_active_runtime,
            runtime_commands::add_custom_runtime,
            runtime_commands::remove_custom_runtime,
            runtime_commands::switch_runtime,
            runtime_commands::plan_runtime_switch,
            runtime_commands::open_runtime_folder,
            runtime_commands::open_runtime_terminal,
            runtime_commands::list_installable_runtimes,
            runtime_commands::install_runtime,
            runtime_commands::uninstall_runtime,
            cloudflared_commands::cloudflared_status,
            cloudflared_commands::cloudflared_install,
            cloudflared_commands::cloudflared_open_download,
            cloudflared_commands::cloudflared_pick_binary,
            cloudflared_commands::cloudflared_set_binary_path,
            cloudflared_commands::cloudflared_clear_binary_path,
            cloudflared_commands::cloudflared_pick_config,
            cloudflared_commands::cloudflared_start_quick_tunnel,
            cloudflared_commands::cloudflared_set_named_bindings,
            cloudflared_commands::cloudflared_stop_tunnel,
            cloudflared_commands::cloudflared_stop_all_tunnels,
            cloudflared_commands::cloudflared_tunnel_status,
            cloudflared_commands::cloudflared_setup_new_domain,
            app_launcher_commands::browse_app_file,
            app_launcher_commands::launch_app,
            app_launcher_commands::kill_app,
            app_launcher_commands::is_app_running,
            app_launcher_commands::check_apps_running,
            app_launcher_commands::scan_installed_apps,
            app_launcher_commands::scan_desktop_apps,
            app_launcher_commands::scan_store_packages,
            app_launcher_commands::extract_app_icon,
            port_commands::find_port_listeners,
            port_commands::kill_port_listeners,
            desktop_embed::desktop_embed_find,
desktop_embed::desktop_embed_attach,
desktop_embed::desktop_embed_attach_wait,
desktop_embed::desktop_embed_relayout,
            desktop_embed::desktop_embed_show,
            desktop_embed::desktop_embed_park,
            desktop_embed::desktop_embed_resume,
            desktop_embed::desktop_embed_detach,
            desktop_embed::desktop_embed_detach_all,
            desktop_embed::desktop_embed_list,
        desktop_embed::desktop_embed_candidates,
        desktop_embed::desktop_embed_running_apps,
        desktop_embed::desktop_embed_process_for_exe,
        desktop_embed::desktop_embed_attach_window,
        desktop_embed::desktop_embed_focus,
        desktop_embed::desktop_embed_set_veil_bgr,
        desktop_embed::desktop_embed_restore,
            update_commands::update_latest_tag,
            update_commands::update_fetch_release_info,
            update_commands::update_download,
            update_commands::update_install,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            // Dev servers / watchers the agent started must not outlive the workbench.
            //
            // Release adopted windows only here, on the real exit path. Hooking
            // every window's CloseRequested used to hand them back mid-session:
            // the main window only hides to the tray (prevent_close), and the
            // AI hub window closes independently of the embedded apps.
            if let tauri::RunEvent::Exit = event {
                agent_proc::kill_all();
                desktop_embed::release_all();
                // 企微 DSH 引擎：常驻 node 子进程同样不能活过应用。
                app.state::<wecom_channel::WecomState>().kill_all_dsh();
            }
        });
}
