use crate::DbState;
use serde::{Deserialize, Serialize};

pub(crate) fn migrate_snippet_library_columns(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(snippets)")?;
    let columns = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    for (name, definition) in [
        ("favorite", "INTEGER NOT NULL DEFAULT 0"),
        ("last_used_at", "TEXT"),
    ] {
        if !columns.contains(name) {
            conn.execute(
                &format!("ALTER TABLE snippets ADD COLUMN {name} {definition}"),
                [],
            )?;
        }
    }
    Ok(())
}

/// Idempotent migration for old databases and fresh installs alike. Keep these
/// additive: legacy max_tokens is the manual request and must not be rewritten.
pub(crate) fn migrate_model_budget_columns(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(ai_models)")?;
    let columns = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    for (name, definition) in [
        ("context_window_tokens", "INTEGER"),
        ("output_budget_mode", "TEXT DEFAULT 'manual'"),
        ("capability_cache", "TEXT"),
    ] {
        if !columns.contains(name) {
            conn.execute(
                &format!("ALTER TABLE ai_models ADD COLUMN {name} {definition}"),
                [],
            )?;
        }
    }
    Ok(())
}

fn model_capability_cache_json(obj: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    let value = obj.get("capability_cache")?;
    let value = match value.as_str() {
        Some(text) => serde_json::from_str(text).ok()?,
        None => value.clone(),
    };
    let cache: crate::model_capability::ModelCapabilityCache =
        serde_json::from_value(value).ok()?;
    let cache = cache.validated_for(
        obj.get("provider")?.as_str()?,
        obj.get("base_url")?.as_str()?,
        obj.get("model")?.as_str()?,
    )?;
    serde_json::to_string(&cache).ok()
}

fn model_output_mode(obj: &serde_json::Map<String, serde_json::Value>) -> &'static str {
    if obj
        .get("output_budget_mode")
        .and_then(|v| v.as_str())
        .is_some_and(|mode| mode.trim().eq_ignore_ascii_case("auto"))
    {
        "auto"
    } else {
        "manual"
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SqlRow {
    #[serde(flatten)]
    pub columns: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DbTable {
    GitAccounts,
    GitRepoConfigs,
    GitHostConfigs,
    HostProfiles,
    WebPlugins,
    UserScripts,
    ScriptTemplates,
    PluginStates,
    RecentProjects,
    GitWorkspaces,
    CursorAccounts,
    AiModels,
    CloudflaredProfiles,
    Snippets,
    Drafts,
    WorkTasks,
    WebPluginHistory,
    AiHubSessions,
    JsonToolHistory,
    McpServers,
    // Test assistant. Order here is only the enum order; import follows the
    // file. FKs are not enforced at runtime (PRAGMA foreign_keys is off), so
    // the whole set must travel together to keep the rows referentially sane.
}

pub fn table_from_key(key: &str) -> Option<DbTable> {
    match key {
        "git_accounts" => Some(DbTable::GitAccounts),
        "git_repo_configs" => Some(DbTable::GitRepoConfigs),
        "git_host_configs" => Some(DbTable::GitHostConfigs),
        "host_profiles" => Some(DbTable::HostProfiles),
        "web_plugins" => Some(DbTable::WebPlugins),
        "user_scripts" => Some(DbTable::UserScripts),
        "script_templates" => Some(DbTable::ScriptTemplates),
        "plugin_states" => Some(DbTable::PluginStates),
        "recent_projects" => Some(DbTable::RecentProjects),
        "git_workspaces" => Some(DbTable::GitWorkspaces),
        "cursor_accounts" => Some(DbTable::CursorAccounts),
        "ai_models" => Some(DbTable::AiModels),
        "cloudflared_profiles" => Some(DbTable::CloudflaredProfiles),
        "snippets" => Some(DbTable::Snippets),
        "drafts" => Some(DbTable::Drafts),
        "work_tasks" => Some(DbTable::WorkTasks),
        "web_plugin_history" => Some(DbTable::WebPluginHistory),
        "ai_hub_sessions" => Some(DbTable::AiHubSessions),
        "json_tool_history" => Some(DbTable::JsonToolHistory),
        "mcp_servers" => Some(DbTable::McpServers),
        _ => None,
    }
}

pub(crate) fn load_sql(table: DbTable) -> &'static str {
    match table {
        DbTable::GitAccounts => "SELECT * FROM git_accounts ORDER BY created_at DESC",
        DbTable::GitRepoConfigs => "SELECT * FROM git_repo_configs ORDER BY created_at DESC",
        DbTable::GitHostConfigs => "SELECT * FROM git_host_configs ORDER BY created_at DESC",
        DbTable::HostProfiles => "SELECT * FROM host_profiles ORDER BY created_at DESC",
        DbTable::WebPlugins => "SELECT * FROM web_plugins ORDER BY \"order\" ASC, added_at DESC",
        DbTable::UserScripts => "SELECT * FROM user_scripts ORDER BY created_at DESC",
        DbTable::ScriptTemplates => "SELECT * FROM script_templates ORDER BY updated_at DESC",
        DbTable::PluginStates => "SELECT * FROM plugin_states ORDER BY updated_at DESC",
        DbTable::RecentProjects => {
            "SELECT * FROM recent_projects ORDER BY last_opened_at DESC LIMIT 200"
        }
        DbTable::GitWorkspaces => "SELECT * FROM git_workspaces ORDER BY created_at DESC",
        DbTable::CursorAccounts => "SELECT * FROM cursor_accounts ORDER BY created_at DESC",
        DbTable::AiModels => "SELECT * FROM ai_models ORDER BY is_default DESC, created_at ASC",
        DbTable::CloudflaredProfiles => {
            "SELECT * FROM cloudflared_profiles ORDER BY created_at DESC"
        }
        DbTable::Snippets => "SELECT * FROM snippets ORDER BY use_count DESC, updated_at DESC",
        DbTable::Drafts => "SELECT * FROM drafts ORDER BY pinned DESC, updated_at DESC",
        DbTable::WorkTasks => "SELECT * FROM work_tasks ORDER BY pinned DESC, updated_at DESC",
        DbTable::WebPluginHistory => {
            "SELECT * FROM web_plugin_history ORDER BY opened_at DESC LIMIT 100"
        }
        DbTable::AiHubSessions => "SELECT * FROM ai_hub_sessions ORDER BY updated_at DESC LIMIT 30",
        DbTable::JsonToolHistory => "SELECT * FROM json_tool_history ORDER BY id DESC LIMIT 20",
        DbTable::McpServers => "SELECT * FROM mcp_servers ORDER BY created_at ASC",
        // Runs keep their tails (64KB each), so the export side caps how many go
        // out; the newest ones are the useful ones.
    }
}

fn delete_sql(table: DbTable) -> &'static str {
    match table {
        DbTable::GitAccounts => "DELETE FROM git_accounts",
        DbTable::GitRepoConfigs => "DELETE FROM git_repo_configs",
        DbTable::GitHostConfigs => "DELETE FROM git_host_configs",
        DbTable::HostProfiles => "DELETE FROM host_profiles",
        DbTable::WebPlugins => "DELETE FROM web_plugins",
        DbTable::UserScripts => "DELETE FROM user_scripts",
        DbTable::ScriptTemplates => "DELETE FROM script_templates",
        DbTable::PluginStates => "DELETE FROM plugin_states",
        DbTable::RecentProjects => "DELETE FROM recent_projects",
        DbTable::GitWorkspaces => "DELETE FROM git_workspaces",
        DbTable::CursorAccounts => "DELETE FROM cursor_accounts",
        DbTable::AiModels => "DELETE FROM ai_models",
        DbTable::CloudflaredProfiles => "DELETE FROM cloudflared_profiles",
        DbTable::Snippets => "DELETE FROM snippets",
        DbTable::Drafts => "DELETE FROM drafts",
        DbTable::WorkTasks => "DELETE FROM work_tasks",
        DbTable::WebPluginHistory => "DELETE FROM web_plugin_history",
        DbTable::AiHubSessions => "DELETE FROM ai_hub_sessions",
        DbTable::JsonToolHistory => "DELETE FROM json_tool_history",
        DbTable::McpServers => "DELETE FROM mcp_servers",
    }
}

fn json_str(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> Result<String, String> {
    obj.get(key)
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("missing or invalid string field: {key}"))
}

fn json_opt_str(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(|v| {
        if v.is_null() {
            None
        } else {
            v.as_str().map(str::to_string)
        }
    })
}

fn json_bool_as_i64(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<i64, String> {
    match obj.get(key) {
        Some(serde_json::Value::Bool(b)) => Ok(if *b { 1 } else { 0 }),
        Some(serde_json::Value::Number(n)) => Ok(n.as_i64().unwrap_or(0)),
        _ => Ok(0),
    }
}

/// Nullable tri-state column (e.g. a test that passed, failed, or never ran).
fn json_opt_i64(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<i64> {
    match obj.get(key) {
        Some(serde_json::Value::Bool(b)) => Some(if *b { 1 } else { 0 }),
        Some(serde_json::Value::Number(n)) => n.as_i64(),
        _ => None,
    }
}

fn json_f64(obj: &serde_json::Map<String, serde_json::Value>, key: &str, default: f64) -> f64 {
    obj.get(key).and_then(|v| v.as_f64()).unwrap_or(default)
}

fn json_i64(obj: &serde_json::Map<String, serde_json::Value>, key: &str, default: i64) -> i64 {
    obj.get(key).and_then(|v| v.as_i64()).unwrap_or(default)
}

fn row_to_map(
    row: &rusqlite::Row,
    column_names: &[String],
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let mut map = serde_json::Map::new();
    for (i, name) in column_names.iter().enumerate() {
        let value = match row.get_ref(i).map_err(|e| e.to_string())? {
            rusqlite::types::ValueRef::Integer(n) => {
                serde_json::Value::Number(serde_json::Number::from(n))
            }
            rusqlite::types::ValueRef::Real(f) => serde_json::Number::from_f64(f)
                .map_or(serde_json::Value::Null, serde_json::Value::Number),
            rusqlite::types::ValueRef::Text(s) => {
                serde_json::Value::String(String::from_utf8_lossy(s).to_string())
            }
            rusqlite::types::ValueRef::Blob(b) => {
                serde_json::Value::String(b.iter().map(|byte| format!("{:02x}", byte)).collect())
            }
            rusqlite::types::ValueRef::Null => serde_json::Value::Null,
        };
        map.insert(name.clone(), value);
    }
    Ok(map)
}

fn insert_row(
    tx: &rusqlite::Transaction<'_>,
    table: DbTable,
    obj: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    match table {
        DbTable::GitAccounts => {
            tx.execute(
                "INSERT INTO git_accounts (id, name, email, color, note, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "name")?,
                    json_str(obj, "email")?,
                    json_str(obj, "color")?,
                    json_opt_str(obj, "note"),
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::GitRepoConfigs => {
            tx.execute(
                "INSERT INTO git_repo_configs (path, name, user_name, email, account_id, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    json_str(obj, "path")?,
                    json_str(obj, "name")?,
                    json_str(obj, "user_name")?,
                    json_str(obj, "email")?,
                    json_opt_str(obj, "account_id"),
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::GitHostConfigs => {
            tx.execute(
                "INSERT INTO git_host_configs (id, host, account_id, note, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "host")?,
                    json_str(obj, "account_id")?,
                    json_opt_str(obj, "note"),
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::HostProfiles => {
            tx.execute(
                "INSERT INTO host_profiles (id, name, content, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "name")?,
                    json_str(obj, "content")?,
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::WebPlugins => {
            tx.execute(
                "INSERT INTO web_plugins (id, name, url, local_path, downloaded_at, added_at, \"group\", tags, \"order\", last_opened_at, open_count, hotkey, is_preset) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "name")?,
                    json_str(obj, "url")?,
                    json_opt_str(obj, "local_path"),
                    json_opt_str(obj, "downloaded_at"),
                    json_str(obj, "added_at")?,
                    json_opt_str(obj, "group").unwrap_or_default(),
                    json_opt_str(obj, "tags").unwrap_or_default(),
                    json_i64(obj, "order", 0),
                    json_opt_str(obj, "last_opened_at"),
                    json_i64(obj, "open_count", 0),
                    json_opt_str(obj, "hotkey").unwrap_or_default(),
                    json_bool_as_i64(obj, "is_preset")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::PluginStates => {
            tx.execute(
                "INSERT INTO plugin_states (plugin_id, enabled, config, updated_at) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![
                    json_str(obj, "plugin_id")?,
                    json_bool_as_i64(obj, "enabled")?,
                    json_str(obj, "config")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::UserScripts => {
            tx.execute(
                "INSERT INTO user_scripts (id, name, description, match_pattern, match_patterns, code, enabled, source_url, preset_id, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "name")?,
                    json_opt_str(obj, "description").unwrap_or_default(),
                    json_opt_str(obj, "match_pattern").unwrap_or_else(|| "<all_urls>".to_string()),
                    json_opt_str(obj, "match_patterns").unwrap_or_else(|| "[\"<all_urls>\"]".to_string()),
                    json_opt_str(obj, "code").unwrap_or_default(),
                    json_bool_as_i64(obj, "enabled")?,
                    json_opt_str(obj, "source_url"),
                    json_opt_str(obj, "preset_id"),
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::ScriptTemplates => {
            tx.execute(
                "INSERT INTO script_templates (id, name, description, match_patterns, code, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "name")?,
                    json_opt_str(obj, "description").unwrap_or_default(),
                    json_opt_str(obj, "match_patterns").unwrap_or_else(|| "[\"<all_urls>\"]".to_string()),
                    json_opt_str(obj, "code").unwrap_or_default(),
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::RecentProjects => {
            tx.execute(
                "INSERT INTO recent_projects (id, path, name, last_opened_at) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![
                    json_i64(obj, "id", 0),
                    json_str(obj, "path")?,
                    json_opt_str(obj, "name"),
                    json_str(obj, "last_opened_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::GitWorkspaces => {
            tx.execute(
                "INSERT INTO git_workspaces (id, path, name, created_at) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![
                    json_i64(obj, "id", 0),
                    json_str(obj, "path")?,
                    json_str(obj, "name")?,
                    json_str(obj, "created_at")?,
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        DbTable::CursorAccounts => {
            tx.execute(
                "INSERT INTO cursor_accounts (id, name, email, color, backup_path, profile_dir, profile_initialized, git_user_name, git_email, password, notes, is_logged_in, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "name")?,
                    json_str(obj, "email")?,
                    json_str(obj, "color")?,
                    json_str(obj, "backup_path")?,
                    json_opt_str(obj, "profile_dir"),
                    json_bool_as_i64(obj, "profile_initialized")?,
                    json_opt_str(obj, "git_user_name"),
                    json_opt_str(obj, "git_email"),
                    json_opt_str(obj, "password"),
                    json_opt_str(obj, "notes"),
                    json_bool_as_i64(obj, "is_logged_in")?,
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::AiModels => {
            tx.execute(
                "INSERT INTO ai_models (id, name, provider, api_key, auth_type, base_url, model, temperature, max_tokens, is_default, last_test_ok, last_test_at, last_test_msg, created_at, updated_at, vision, vision_mode, context_window_tokens, output_budget_mode, capability_cache) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "name")?,
                    json_str(obj, "provider")?,
                    crate::secret_protect::protect_secret(&json_str(obj, "api_key")?)?,
                    json_opt_str(obj, "auth_type").unwrap_or_else(|| "api".to_string()),
                    json_str(obj, "base_url")?,
                    json_str(obj, "model")?,
                    json_f64(obj, "temperature", 0.7),
                    json_i64(obj, "max_tokens", 4096),
                    json_bool_as_i64(obj, "is_default")?,
                    json_opt_i64(obj, "last_test_ok"),
                    json_opt_str(obj, "last_test_at"),
                    json_opt_str(obj, "last_test_msg"),
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                    json_opt_i64(obj, "vision").unwrap_or(0),
                    json_opt_str(obj, "vision_mode").unwrap_or_else(|| "auto".to_string()),
                    obj.get("context_window_tokens").and_then(|v| v.as_i64()).filter(|v| (4_096..=2_000_000).contains(v)),
                    model_output_mode(obj),
                    model_capability_cache_json(obj),
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::CloudflaredProfiles => {
            tx.execute(
                "INSERT INTO cloudflared_profiles (id, name, hostname, local_url, token, auth_mode, config_path, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "name")?,
                    json_str(obj, "hostname")?,
                    json_str(obj, "local_url")?,
                    json_opt_str(obj, "token").unwrap_or_default(),
                    json_opt_str(obj, "auth_mode").unwrap_or_else(|| "token".to_string()),
                    json_opt_str(obj, "config_path"),
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::Snippets => {
            tx.execute(
                "INSERT INTO snippets (id, name, content, tags, params, use_count, created_at, updated_at, kind, scenario, task_bind, favorite, last_used_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "name")?,
                    json_str(obj, "content")?,
                    json_opt_str(obj, "tags").unwrap_or_default(),
                    json_opt_str(obj, "params").unwrap_or_default(),
                    json_i64(obj, "use_count", 0),
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                    json_opt_str(obj, "kind").unwrap_or_else(|| "text".to_string()),
                    json_opt_str(obj, "scenario"),
                    json_opt_str(obj, "task_bind"),
                    if obj.get("favorite").and_then(|value| value.as_bool()).unwrap_or(false) || json_i64(obj, "favorite", 0) != 0 { 1 } else { 0 },
                    json_opt_str(obj, "last_used_at"),
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::Drafts => {
            tx.execute(
                "INSERT INTO drafts (id, title, content, pinned, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_opt_str(obj, "title").unwrap_or_default(),
                    json_str(obj, "content")?,
                    json_bool_as_i64(obj, "pinned")?,
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::WorkTasks => {
            tx.execute(
                "INSERT INTO work_tasks (id, title, notes, tags, status, work_date, pinned, created_at, updated_at, done_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_opt_str(obj, "title").unwrap_or_default(),
                    json_opt_str(obj, "notes").unwrap_or_default(),
                    json_opt_str(obj, "tags").unwrap_or_default(),
                    json_opt_str(obj, "status").unwrap_or_else(|| "open".to_string()),
                    json_opt_str(obj, "work_date"),
                    json_bool_as_i64(obj, "pinned")?,
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                    json_opt_str(obj, "done_at"),
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        DbTable::WebPluginHistory => {
            tx.execute(
                "INSERT INTO web_plugin_history (plugin_id, url, name, opened_at) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![
                    json_str(obj, "plugin_id")?,
                    json_str(obj, "url")?,
                    json_str(obj, "name")?,
                    json_str(obj, "opened_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::AiHubSessions => {
            tx.execute(
                "INSERT INTO ai_hub_sessions (id, title, task, turns, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "title")?,
                    json_opt_str(obj, "task").unwrap_or_else(|| "none".to_string()),
                    json_opt_str(obj, "turns").unwrap_or_else(|| "[]".to_string()),
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::JsonToolHistory => {
            tx.execute(
                "INSERT INTO json_tool_history (input, output, path, ok, nodes, chars, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    json_str(obj, "input")?,
                    json_str(obj, "output")?,
                    json_opt_str(obj, "path").unwrap_or_default(),
                    json_bool_as_i64(obj, "ok")?,
                    json_i64(obj, "nodes", 0),
                    json_i64(obj, "chars", 0),
                    json_str(obj, "created_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
        DbTable::McpServers => {
            tx.execute(
                "INSERT INTO mcp_servers (id, name, command, args, enabled, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    json_str(obj, "id")?,
                    json_str(obj, "name")?,
                    json_str(obj, "command")?,
                    json_opt_str(obj, "args").unwrap_or_default(),
                    json_bool_as_i64(obj, "enabled")?,
                    json_str(obj, "created_at")?,
                    json_str(obj, "updated_at")?,
                ],
            ).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn db_load(
    state: tauri::State<'_, DbState>,
    table: DbTable,
) -> Result<Vec<SqlRow>, String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    load_rows(&conn, table)
}

fn load_rows(conn: &rusqlite::Connection, table: DbTable) -> Result<Vec<SqlRow>, String> {
    let sql = load_sql(table);
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let column_names: Vec<String> = stmt.column_names().into_iter().map(String::from).collect();
    let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
    let mut results = Vec::new();
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        results.push(SqlRow {
            columns: row_to_map(row, &column_names)?,
        });
    }
    if table == DbTable::AiModels {
        for row in &mut results {
            let mode = model_output_mode(&row.columns);
            let cache = model_capability_cache_json(&row.columns);
            row.columns.insert("output_budget_mode".into(), mode.into());
            row.columns.insert(
                "capability_cache".into(),
                cache
                    .map(serde_json::Value::String)
                    .unwrap_or(serde_json::Value::Null),
            );
            if let Some(serde_json::Value::String(key)) = row.columns.get_mut("api_key") {
                match crate::secret_protect::unprotect_secret(key) {
                    Ok(plain) => *key = plain,
                    Err(e) => {
                        eprintln!("[ai_models] api_key unprotect failed: {e}");
                    }
                }
            }
        }
    }
    Ok(results)
}

#[tauri::command]
pub async fn db_save(
    state: tauri::State<'_, DbState>,
    table: DbTable,
    rows: Vec<serde_json::Value>,
) -> Result<(), String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    // WAL + busy_timeout lets concurrent readers proceed while we write and
    // retries on lock contention instead of failing immediately.
    let _ = conn.execute_batch("PRAGMA busy_timeout=8000; PRAGMA synchronous=NORMAL;");
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败: {e}"))?;
    tx.execute(delete_sql(table), [])
        .map_err(|e| format!("清空表失败: {e}"))?;
    for row in rows {
        let obj = row
            .as_object()
            .ok_or_else(|| "each row must be a JSON object".to_string())?
            .clone();
        insert_row(&tx, table, &obj)?;
    }
    if matches!(table, DbTable::AiHubSessions) {
        crate::agent_task::prune_deleted_sessions(&tx)
            .map_err(|e| format!("清理任务检查点失败: {e}"))?;
        crate::agent_transcript::prune(&tx).map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| format!("提交事务失败: {e}"))?;
    Ok(())
}

/// 设置副本的一行：`value` 为 null / 缺省表示删除该键。
#[derive(Debug, Deserialize)]
pub struct SettingsEntry {
    pub key: String,
    #[serde(default)]
    pub value: Option<serde_json::Value>,
}

/// 读出全部设置副本（键 → 值）。localStorage 仍是主存，这份用于重装 / 清缓存后回填。
/// 坏行直接跳过，不让一条脏数据拖垮整份设置。
#[tauri::command]
pub async fn settings_load(
    state: tauri::State<'_, DbState>,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT key, value FROM app_settings")
        .map_err(|e| format!("读取设置失败: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            let key: String = row.get(0)?;
            let raw: String = row.get(1)?;
            Ok((key, raw))
        })
        .map_err(|e| format!("读取设置失败: {e}"))?;
    let mut out = serde_json::Map::new();
    for (key, raw) in rows.flatten() {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) {
            out.insert(key, value);
        }
    }
    Ok(out)
}

/// 按键增量写入设置副本：只写本次真正变化的键，未涉及的键不动。
#[tauri::command]
pub async fn settings_patch(
    state: tauri::State<'_, DbState>,
    entries: Vec<SettingsEntry>,
) -> Result<(), String> {
    if entries.is_empty() {
        return Ok(());
    }
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    let _ = conn.execute_batch(
        "PRAGMA busy_timeout=8000; PRAGMA synchronous=NORMAL;
         CREATE TABLE IF NOT EXISTS app_settings (
             key TEXT PRIMARY KEY,
             value TEXT NOT NULL,
             updated_at TEXT NOT NULL
         );",
    );
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败: {e}"))?;
    for entry in entries {
        match entry.value {
            None => {
                tx.execute(
                    "DELETE FROM app_settings WHERE key = ?1",
                    rusqlite::params![entry.key],
                )
                .map_err(|e| format!("删除设置失败: {e}"))?;
            }
            Some(value) => {
                tx.execute(
                    "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, datetime('now'))
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    rusqlite::params![entry.key, value.to_string()],
                )
                .map_err(|e| format!("写入设置失败: {e}"))?;
            }
        }
    }
    tx.commit().map_err(|e| format!("提交事务失败: {e}"))?;
    Ok(())
}

/// Tables renamed after release. Must run before `CREATE TABLE IF NOT EXISTS`, otherwise
/// an empty table under the new name would block the rename and orphan the old rows.
const RENAMED_TABLES: &[(&str, &str)] = &[("quick_ask_sessions", "ai_hub_sessions")];

pub(crate) fn migrate_renamed_tables(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    let exists = |name: &str| -> rusqlite::Result<bool> {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
    };
    for (old, new) in RENAMED_TABLES {
        if exists(old)? && !exists(new)? {
            conn.execute_batch(&format!("ALTER TABLE {old} RENAME TO {new};"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn prompt_library_metadata_migrates_and_round_trips() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE snippets (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, content TEXT NOT NULL,
            tags TEXT DEFAULT '', params TEXT DEFAULT '', use_count INTEGER DEFAULT 0,
            created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
            kind TEXT DEFAULT 'prompt', scenario TEXT, task_bind TEXT
        ); INSERT INTO snippets (id,name,content,created_at,updated_at) VALUES ('old','旧模板','正文','2026-01-01','2026-01-02');").unwrap();
        migrate_snippet_library_columns(&conn).unwrap();
        migrate_snippet_library_columns(&conn).unwrap();
        let row = load_rows(&conn, DbTable::Snippets)
            .unwrap()
            .remove(0)
            .columns;
        assert_eq!(row["favorite"], 0);
        assert!(row["last_used_at"].is_null());
        let mut row = row;
        row.insert("favorite".into(), serde_json::json!(1));
        row.insert("last_used_at".into(), serde_json::json!("2026-12-09"));
        let tx = conn.unchecked_transaction().unwrap();
        tx.execute("DELETE FROM snippets", []).unwrap();
        insert_row(&tx, DbTable::Snippets, &row).unwrap();
        tx.commit().unwrap();
        let row = load_rows(&conn, DbTable::Snippets)
            .unwrap()
            .remove(0)
            .columns;
        assert_eq!(row["favorite"], 1);
        assert_eq!(row["last_used_at"], "2026-12-09");
        assert_eq!(row["updated_at"], "2026-01-02");
        let mut legacy = row;
        legacy.remove("favorite");
        legacy.remove("last_used_at");
        let tx = conn.unchecked_transaction().unwrap();
        tx.execute("DELETE FROM snippets", []).unwrap();
        insert_row(&tx, DbTable::Snippets, &legacy).unwrap();
        tx.commit().unwrap();
        let row = load_rows(&conn, DbTable::Snippets)
            .unwrap()
            .remove(0)
            .columns;
        assert_eq!(row["favorite"], 0);
        assert!(row["last_used_at"].is_null());
    }

    #[test]
    fn renamed_tables_keep_their_rows() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE quick_ask_sessions (id TEXT PRIMARY KEY, title TEXT NOT NULL);
             INSERT INTO quick_ask_sessions VALUES ('s1', 'old chat');",
        )
        .unwrap();
        migrate_renamed_tables(&conn).unwrap();
        let title: String = conn
            .query_row(
                "SELECT title FROM ai_hub_sessions WHERE id = 's1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(title, "old chat");
        // Second run (already migrated) is a no-op.
        migrate_renamed_tables(&conn).unwrap();
        // Fresh install: nothing to rename.
        let fresh = Connection::open_in_memory().unwrap();
        migrate_renamed_tables(&fresh).unwrap();
    }

    fn mem_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE git_accounts (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, email TEXT NOT NULL,
                color TEXT NOT NULL, note TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
            );
            CREATE TABLE recent_projects (
                id INTEGER PRIMARY KEY, path TEXT NOT NULL, name TEXT, last_opened_at TEXT NOT NULL
            );
        "#,
        )
        .unwrap();
        conn
    }

    #[test]
    fn git_accounts_roundtrip() {
        let conn = mem_conn();
        let tx = conn.unchecked_transaction().unwrap();
        let mut map = serde_json::Map::new();
        map.insert("id".into(), "a1".into());
        map.insert("name".into(), "Test".into());
        map.insert("email".into(), "t@example.com".into());
        map.insert("color".into(), "#000".into());
        map.insert("created_at".into(), "2024-01-01".into());
        map.insert("updated_at".into(), "2024-01-01".into());
        insert_row(&tx, DbTable::GitAccounts, &map).unwrap();
        tx.commit().unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM git_accounts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    /// The test-result columns must survive the whole-table save, including the
    /// "never tested" case where they stay NULL.
    #[test]
    fn ai_models_roundtrip_keeps_last_test_columns() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            r#"CREATE TABLE ai_models (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, provider TEXT NOT NULL,
                api_key TEXT NOT NULL, auth_type TEXT DEFAULT 'api', base_url TEXT NOT NULL,
                model TEXT NOT NULL, temperature REAL DEFAULT 0.7, max_tokens INTEGER DEFAULT 4096,
                is_default INTEGER DEFAULT 0, last_test_ok INTEGER, last_test_at TEXT,
                last_test_msg TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
                vision INTEGER DEFAULT 0, vision_mode TEXT DEFAULT 'auto', context_window_tokens INTEGER
            );"#,
        )
        .unwrap();
        super::migrate_model_budget_columns(&conn).unwrap();

        let base = |id: &str| {
            let mut map = serde_json::Map::new();
            map.insert("id".into(), id.into());
            map.insert("name".into(), "m".into());
            map.insert("provider".into(), "openai".into());
            map.insert("api_key".into(), "k".into());
            map.insert("base_url".into(), "http://x".into());
            map.insert("model".into(), "gpt".into());
            map.insert("created_at".into(), "2026-01-01".into());
            map.insert("updated_at".into(), "2026-01-01".into());
            map
        };
        let mut tested = base("t1");
        tested.insert("last_test_ok".into(), true.into());
        tested.insert("last_test_at".into(), "2026-09-19T00:00:00Z".into());
        tested.insert("last_test_msg".into(), "ok".into());
        let mut failed = base("t2");
        failed.insert("last_test_ok".into(), false.into());
        failed.insert("last_test_at".into(), "2026-09-19T00:00:00Z".into());
        failed.insert("last_test_msg".into(), serde_json::Value::Null);
        tested.insert("vision".into(), 1.into());
        tested.insert("vision_mode".into(), "vision".into());

        let tx = conn.unchecked_transaction().unwrap();
        insert_row(&tx, DbTable::AiModels, &tested).unwrap();
        insert_row(&tx, DbTable::AiModels, &failed).unwrap();
        insert_row(&tx, DbTable::AiModels, &base("t3")).unwrap();
        tx.commit().unwrap();

        let read = |id: &str| -> (Option<i64>, Option<String>, Option<String>) {
            conn.query_row(
                "SELECT last_test_ok, last_test_at, last_test_msg FROM ai_models WHERE id = ?1",
                [id],
                |row| {
                    Ok((
                        row.get::<_, Option<i64>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .unwrap()
        };
        assert_eq!(read("t1").0, Some(1));
        assert_eq!(read("t1").2.as_deref(), Some("ok"));
        let vision = |id: &str| -> i64 {
            conn.query_row("SELECT vision FROM ai_models WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .unwrap()
        };
        assert_eq!(vision("t1"), 1);
        // Rows saved by an older frontend (no `vision` key) stay off.
        assert_eq!(vision("t3"), 0);
        let vision_mode = |id: &str| -> String {
            conn.query_row(
                "SELECT vision_mode FROM ai_models WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert_eq!(vision_mode("t1"), "vision");
        // Older frontend without `vision_mode` falls back to auto.
        assert_eq!(vision_mode("t3"), "auto");
        assert_eq!(read("t2").0, Some(0));
        assert_eq!(read("t2").2, None);
        let never = read("t3");
        assert_eq!(never.0, None);
        assert_eq!(never.1, None);
    }

    #[test]
    fn ai_model_budget_migration_preserves_legacy_and_roundtrips_explicit_metadata() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE ai_models (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, provider TEXT NOT NULL,
                api_key TEXT NOT NULL, auth_type TEXT DEFAULT 'api', base_url TEXT NOT NULL,
                model TEXT NOT NULL, temperature REAL DEFAULT 0.7, max_tokens INTEGER DEFAULT 4096,
                is_default INTEGER DEFAULT 0, last_test_ok INTEGER, last_test_at TEXT,
                last_test_msg TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
                vision INTEGER DEFAULT 0, vision_mode TEXT DEFAULT 'auto'
            );
            INSERT INTO ai_models (id,name,provider,api_key,base_url,model,max_tokens,created_at,updated_at)
                VALUES ('old','Legacy','custom','','https://api.test/v1','old-model',65000,'2026-01-01','2026-01-01');"
        ).unwrap();
        super::migrate_model_budget_columns(&conn).unwrap();
        super::migrate_model_budget_columns(&conn).unwrap();
        let old = super::load_rows(&conn, DbTable::AiModels)
            .unwrap()
            .remove(0)
            .columns;
        assert_eq!(old["max_tokens"], 65_000);
        assert_eq!(old["output_budget_mode"], "manual");
        assert!(old["context_window_tokens"].is_null());
        assert!(old["capability_cache"].is_null());
        let mut fresh = old.clone();
        fresh.insert("id".into(), "new".into());
        fresh.insert("provider".into(), " OpenAI ".into());
        fresh.insert("model".into(), " gpt-4o ".into());
        fresh.insert("output_budget_mode".into(), "auto".into());
        fresh.insert("context_window_tokens".into(), 70_000.into());
        fresh.insert(
            "capability_cache".into(),
            serde_json::json!({
                "provider":"openai", "baseUrl":" https://api.test/v1/// ", "model":"gpt-4o",
                "contextWindowTokens":90000, "maxOutputTokens":6000, "apiKey":"must-not-be-stored"
            })
            .to_string()
            .into(),
        );
        let tx = conn.unchecked_transaction().unwrap();
        insert_row(&tx, DbTable::AiModels, &fresh).unwrap();
        tx.commit().unwrap();
        let rows = super::load_rows(&conn, DbTable::AiModels).unwrap();
        let saved = &rows
            .iter()
            .find(|r| r.columns["id"] == "new")
            .unwrap()
            .columns;
        assert_eq!(saved["output_budget_mode"], "auto");
        assert_eq!(saved["context_window_tokens"], 70_000);
        let cache: serde_json::Value =
            serde_json::from_str(saved["capability_cache"].as_str().unwrap()).unwrap();
        assert_eq!(cache["provider"], "openai");
        assert_eq!(cache["baseUrl"], "https://api.test/v1");
        assert_eq!(cache["model"], "gpt-4o");
        assert_eq!(cache["maxOutputTokens"], 6000);
        assert!(cache.get("apiKey").is_none());
        // A full-table save/reload must retain both old and new budgets.
        let tx = conn.unchecked_transaction().unwrap();
        tx.execute("DELETE FROM ai_models", []).unwrap();
        for row in &rows {
            insert_row(&tx, DbTable::AiModels, &row.columns).unwrap();
        }
        tx.commit().unwrap();
        let rows = super::load_rows(&conn, DbTable::AiModels).unwrap();
        assert_eq!(
            rows.iter()
                .find(|r| r.columns["id"] == "old")
                .unwrap()
                .columns["max_tokens"],
            65_000
        );
        // Changing the connection invalidates the cache on load, even before a save.
        conn.execute(
            "UPDATE ai_models SET base_url='https://other.test/v1' WHERE id='new'",
            [],
        )
        .unwrap();
        let rows = super::load_rows(&conn, DbTable::AiModels).unwrap();
        assert!(rows
            .iter()
            .find(|r| r.columns["id"] == "new")
            .unwrap()
            .columns["capability_cache"]
            .is_null());
        // Mismatched caches cannot be imported back onto the changed identity.
        fresh.insert("base_url".into(), "https://other.test/v1".into());
        fresh.insert("id".into(), "stale".into());
        let tx = conn.unchecked_transaction().unwrap();
        insert_row(&tx, DbTable::AiModels, &fresh).unwrap();
        tx.commit().unwrap();
        let raw: Option<String> = conn
            .query_row(
                "SELECT capability_cache FROM ai_models WHERE id='stale'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(raw.is_none());
    }

    #[test]
    fn db_save_atomicity_transaction_rolls_back() {
        // Proves the transactional pattern: a failure mid-write must not leave
        // the table half-written. We run the same logic as db_save manually.
        let conn = mem_conn();
        {
            let tx = conn.unchecked_transaction().unwrap();

            let mut row1 = serde_json::Map::new();
            row1.insert("id".into(), "a1".into());
            row1.insert("name".into(), "First".into());
            row1.insert("email".into(), "f@e.com".into());
            row1.insert("color".into(), "#000".into());
            row1.insert("created_at".into(), "2024-01-01".into());
            row1.insert("updated_at".into(), "2024-01-01".into());
            insert_row(&tx, DbTable::GitAccounts, &row1).unwrap();

            // Second row is missing required fields — insert must fail.
            let row2 = serde_json::Map::new();
            let fail = insert_row(&tx, DbTable::GitAccounts, &row2);
            assert!(fail.is_err(), "expected insert of invalid row to fail");

            // Drop tx without commit → rollback. The valid first row must NOT persist.
        }
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM git_accounts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            count, 0,
            "transaction should have rolled back the valid row"
        );
    }

    #[test]
    fn rejects_non_object_rows() {
        let v = serde_json::Value::String("bad".into());
        assert!(v.as_object().is_none());
    }
}
