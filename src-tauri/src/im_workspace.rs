//! The IM platform has one authoritative versioned SQLite document.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::collections::HashSet;

pub(crate) fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS im_workspace (
        id INTEGER PRIMARY KEY CHECK(id = 1), revision INTEGER NOT NULL,
        document TEXT NOT NULL, updated_at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS im_mcp_grants (
        id TEXT PRIMARY KEY, document TEXT NOT NULL, token_hash TEXT NOT NULL,
        revoked_at INTEGER);
        CREATE TABLE IF NOT EXISTS im_workspace_migration_backup (
        id INTEGER PRIMARY KEY CHECK(id=1), schema_version INTEGER NOT NULL,
        created_at INTEGER NOT NULL, initial_revision INTEGER NOT NULL,
        legacy_settings_ciphertext TEXT NOT NULL,
        imported_document_ciphertext TEXT NOT NULL);",
    )
}

pub(crate) fn load(conn: &Connection) -> Result<Option<Value>, String> {
    let raw: Option<String> = conn
        .query_row("SELECT document FROM im_workspace WHERE id = 1", [], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?;
    raw.map(|raw| serde_json::from_str(&raw).map_err(|e| format!("IM 配置损坏：{e}")))
        .transpose()
}

fn items<'a>(workspace: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    workspace
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("IM 配置 {key} 必须是数组"))
}

fn unique_ids(workspace: &Value, key: &str) -> Result<HashSet<String>, String> {
    let mut ids = HashSet::new();
    let values = items(workspace, key)?;
    if values.len() > 1000 {
        return Err(format!("{key} 最多保存 1000 项"));
    }
    for value in values {
        let id = value.get("id").and_then(Value::as_str).unwrap_or("");
        if id.is_empty()
            || id.len() > 160
            || id.chars().any(char::is_control)
            || !ids.insert(id.to_string())
        {
            return Err(format!("{key} 有缺失、过长或重复的 id"));
        }
    }
    Ok(ids)
}

pub(crate) fn skill_name_valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && name != "."
        && name != ".."
}

pub(crate) fn validate(workspace: &Value) -> Result<(), String> {
    if workspace.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err("不支持的 IM 配置版本".into());
    }
    if workspace
        .get("revision")
        .and_then(Value::as_u64)
        .filter(|n| *n < i64::MAX as u64)
        .is_none()
    {
        return Err("IM 配置 revision 无效".into());
    }
    let profiles = unique_ids(workspace, "profiles")?;
    let connectors = unique_ids(workspace, "connectors")?;
    unique_ids(workspace, "accounts")?;
    for account in items(workspace, "accounts")? {
        if !matches!(
            account.get("channel").and_then(Value::as_str),
            Some("wecom" | "weixin")
        ) {
            return Err("BOT 通道只能为 wecom / weixin".into());
        }
        let profile = account
            .get("profileId")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !profiles.contains(profile) {
            return Err(format!("BOT 引用了不存在的能力方案：{profile}"));
        }
        if !account.get("credentials").is_some_and(Value::is_object)
            || !account.get("access").is_some_and(Value::is_object)
        {
            return Err("BOT 凭据及准入配置必须是对象".into());
        }
    }
    for profile in items(workspace, "profiles")? {
        if !profile.get("config").is_some_and(Value::is_object) {
            return Err("能力方案 config 必须是对象".into());
        }
        if profile
            .get("revision")
            .and_then(Value::as_u64)
            .filter(|n| *n < i64::MAX as u64)
            .is_none()
        {
            return Err("能力方案 revision 无效".into());
        }
        for field in ["skillNames", "mcpServerIds", "connectorIds"] {
            let refs = profile
                .get(field)
                .and_then(Value::as_array)
                .ok_or_else(|| format!("能力方案 {field} 必须是数组"))?;
            if refs.iter().any(|v| v.as_str().is_none()) {
                return Err(format!("能力方案 {field} 只能包含字符串"));
            }
            if field == "connectorIds"
                && refs
                    .iter()
                    .any(|v| !connectors.contains(v.as_str().unwrap_or("")))
            {
                return Err("能力方案引用了不存在的连接器".into());
            }
        }
        let mut roles = HashSet::new();
        for id in profile["connectorIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let connector = items(workspace, "connectors")?
                .iter()
                .find(|c| c["id"] == id)
                .ok_or("能力方案引用了不存在的连接器")?;
            let kind = connector["kind"].as_str().unwrap_or("");
            let role = if kind == "notification" {
                format!(
                    "notification:{}",
                    connector["config"]["service"].as_str().unwrap_or("wecom")
                )
            } else {
                kind.to_string()
            };
            if !roles.insert(role) {
                return Err("一个能力方案只能绑定一个日志源、一个企微业务连接器，以及每个平台一个通知连接器".into());
            }
        }
    }
    for connector in items(workspace, "connectors")? {
        if !matches!(
            connector.get("kind").and_then(Value::as_str),
            Some("skywalking" | "wecom-business" | "notification")
        ) {
            return Err("未知连接器类型".into());
        }
        if !connector.get("config").is_some_and(Value::is_object) {
            return Err("连接器 config 必须是对象".into());
        }
        if connector["kind"] == "notification"
            && connector["config"]
                .get("service")
                .is_some_and(|s| !matches!(s.as_str(), Some("wecom" | "feishu" | "dingtalk")))
        {
            return Err("未知通知平台".into());
        }
    }
    let mut names = HashSet::new();
    for skill in items(workspace, "skills")? {
        let name = skill.get("name").and_then(Value::as_str).unwrap_or("");
        if !skill_name_valid(name) || !names.insert(name) {
            return Err("技能名称无效或重复".into());
        }
        if !matches!(
            skill.get("source").and_then(Value::as_str),
            Some("builtin" | "custom" | "project" | "global")
        ) {
            return Err("未知技能来源".into());
        }
        if skill
            .get("body")
            .and_then(Value::as_str)
            .is_none_or(|s| s.len() > 128_000)
        {
            return Err("技能正文缺失或超过 128KB".into());
        }
    }
    if serde_json::to_vec(workspace)
        .map_err(|e| e.to_string())?
        .len()
        > 8 * 1024 * 1024
    {
        return Err("IM 配置超过 8MB 上限".into());
    }
    Ok(())
}

fn seal_secrets(value: &mut Value) -> Result<(), String> {
    match value {
        Value::Object(object) => {
            for (key, child) in object.iter_mut() {
                if matches!(
                    key.as_str(),
                    "botSecret"
                        | "botToken"
                        | "corpSecret"
                        | "skywalkingHeader"
                        | "webhookUrl"
                        | "webhookFeishu"
                        | "webhookDingtalk"
                        | "header"
                        | "apiKey"
                        | "webSearchKey"
                ) {
                    if let Some(raw) = child.as_str() {
                        *child = Value::String(crate::secret_protect::protect_secret(raw)?);
                    }
                } else {
                    seal_secrets(child)?;
                }
            }
            if object.get("kind").and_then(Value::as_str) == Some("notification") {
                if let Some(url) = object.get_mut("config").and_then(|c| c.get_mut("url")) {
                    if let Some(raw) = url.as_str() {
                        *url = Value::String(crate::secret_protect::protect_secret(raw)?);
                    }
                }
            }
        }
        Value::Array(values) => {
            for child in values {
                seal_secrets(child)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Compare only a profile's effective resources. Cosmetic changes to unrelated
/// accounts/connectors cannot restart a running profile; edits to a selected
/// connector or custom skill cannot hide behind an unchanged revision either.
fn effective_profile(workspace: &Value, profile: &Value) -> Value {
    let selected = |field: &str, items: &str, key: &str| {
        profile[field]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|id| {
                workspace[items]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|item| item[key] == id)
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .collect::<Vec<_>>()
    };
    serde_json::json!({"config":profile["config"],"skillNames":profile["skillNames"],"mcpServerIds":profile["mcpServerIds"],"connectorIds":profile["connectorIds"],"boundConnectors":selected("connectorIds","connectors","id"),"boundSkills":selected("skillNames","skills","name")})
}

fn advance_profile_revisions(workspace: &mut Value, previous: &Value) -> Result<(), String> {
    let updates = items(workspace, "profiles")?
        .iter()
        .map(|profile| {
            let Some(old) = previous["profiles"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|p| p["id"] == profile["id"])
            else {
                return Ok(profile["revision"].as_u64().unwrap_or(1).max(1));
            };
            let prior = old["revision"].as_u64().unwrap_or(0);
            let changed = effective_profile(previous, old) != effective_profile(workspace, profile);
            let minimum = prior
                .checked_add(u64::from(changed))
                .filter(|n| *n < i64::MAX as u64)
                .ok_or("能力方案版本超出范围")?;
            Ok(profile["revision"].as_u64().unwrap_or(0).max(minimum))
        })
        .collect::<Result<Vec<_>, String>>()?;
    for (profile, revision) in workspace["profiles"]
        .as_array_mut()
        .ok_or("能力方案配置损坏")?
        .iter_mut()
        .zip(updates)
    {
        profile["revision"] = Value::from(revision);
    }
    Ok(())
}

fn capture_migration_backup(
    tx: &rusqlite::Transaction<'_>,
    workspace: &Value,
    supplement: Option<Value>,
) -> Result<(), String> {
    let mut settings = serde_json::Map::new();
    if let Some(Value::Object(values)) = supplement {
        for (key, value) in values {
            if key.starts_with("wecom") || key.starts_with("weixin") {
                settings.insert(key, value);
            }
        }
    }
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='app_settings')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if exists {
        let mut statement = tx
            .prepare(
                "SELECT key,value FROM app_settings WHERE key LIKE 'wecom%' OR key LIKE 'weixin%'",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (key, raw) = row.map_err(|e| e.to_string())?;
            let value = serde_json::from_str(&raw).unwrap_or(Value::String(raw));
            // SQLite is the authoritative pre-import source; browser-only legacy
            // values merely fill entries the older desktop never persisted.
            settings.insert(key, value);
        }
    }
    let legacy = serde_json::to_string(&settings).map_err(|e| e.to_string())?;
    let imported = serde_json::to_string(workspace).map_err(|e| e.to_string())?;
    let legacy = crate::secret_protect::protect_secret(&legacy)?;
    let imported = crate::secret_protect::protect_secret(&imported)?;
    tx.execute("INSERT OR IGNORE INTO im_workspace_migration_backup(id,schema_version,created_at,initial_revision,legacy_settings_ciphertext,imported_document_ciphertext) VALUES(1,1,?1,?2,?3,?4)",params![chrono::Utc::now().timestamp_millis(),workspace["revision"].as_i64().unwrap_or(1),legacy,imported]).map_err(|e|e.to_string())?;
    Ok(())
}

/// Revision zero also implements an atomic, once-only import: a second importer
/// gets a conflict instead of replacing already migrated user data.
pub(crate) fn save(conn: &mut Connection, workspace: Value) -> Result<Value, String> {
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let workspace = save_in_transaction(&tx, workspace)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(workspace)
}

/// The caller owns the transaction so resource rows and reference cleanup can
/// commit with the same revision CAS as the authoritative workspace document.
pub(crate) fn save_in_transaction(
    tx: &rusqlite::Transaction<'_>,
    mut workspace: Value,
) -> Result<Value, String> {
    validate(&workspace)?;
    let expected = workspace["revision"].as_u64().unwrap() as i64;
    // This optional migration envelope is never kept in the live workspace or
    // returned by load/save. Only the one-time encrypted recovery row owns it.
    let supplement = workspace
        .as_object_mut()
        .and_then(|object| object.remove("legacySnapshot"));
    seal_secrets(&mut workspace)?;
    let previous = load(tx)?;
    let current = previous
        .as_ref()
        .and_then(|w| w["revision"].as_i64())
        .unwrap_or(0);
    if expected != current {
        return Err(format!(
            "IM_WORKSPACE_CONFLICT: 配置已更新（当前版本 {current}），请重新加载后再保存"
        ));
    }
    if let Some(previous) = &previous {
        advance_profile_revisions(&mut workspace, previous)?;
    }
    // Persist the binding epoch even when the BOT is offline. Returning to a
    // previously bound Codex profile must not resurrect its prior history.
    for account in workspace["accounts"].as_array_mut().ok_or("BOT 配置损坏")? {
        let old = previous
            .as_ref()
            .and_then(|doc| doc["accounts"].as_array())
            .and_then(|accounts| accounts.iter().find(|old| old["id"] == account["id"]));
        let revision = match old {
            Some(old) if old["profileId"] == account["profileId"] => {
                old["bindingRevision"].as_u64().unwrap_or(0)
            }
            _ => (current + 1) as u64,
        };
        account["bindingRevision"] = Value::from(revision);
    }
    workspace["revision"] = Value::from(current + 1);
    if previous.is_none() {
        capture_migration_backup(tx, &workspace, supplement)?;
    }
    let raw = serde_json::to_string(&workspace).map_err(|e| e.to_string())?;
    tx.execute("INSERT INTO im_workspace (id,revision,document,updated_at) VALUES (1,?1,?2,?3)
        ON CONFLICT(id) DO UPDATE SET revision=excluded.revision,document=excluded.document,updated_at=excluded.updated_at",
        params![current + 1, raw, chrono::Utc::now().timestamp_millis()]).map_err(|e| e.to_string())?;
    Ok(workspace)
}

#[tauri::command]
pub fn im_workspace_load(state: tauri::State<'_, crate::DbState>) -> Result<Option<Value>, String> {
    load(&*state.conn.lock().map_err(|e| e.to_string())?)
}

#[tauri::command]
pub fn im_workspace_save(
    workspace: Value,
    state: tauri::State<'_, crate::DbState>,
) -> Result<Value, String> {
    save(
        &mut *state.conn.lock().map_err(|e| e.to_string())?,
        workspace,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn empty() -> Value {
        json!({"schemaVersion":1,"revision":0,"accounts":[],"profiles":[],"connectors":[],"skills":[]})
    }
    #[test]
    fn revision_prevents_double_migration_and_stale_writes() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        assert!(load(&db).unwrap().is_none());
        let first = save(&mut db, empty()).unwrap();
        assert_eq!(first["revision"], 1);
        assert!(save(&mut db, empty())
            .unwrap_err()
            .starts_with("IM_WORKSPACE_CONFLICT"));
        assert_eq!(save(&mut db, first).unwrap()["revision"], 2);
    }
    #[test]
    fn rejects_dangling_references_before_touching_database() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        let mut value = empty();
        value["accounts"] = json!([{"id":"a","channel":"weixin","profileId":"missing","credentials":{},"access":{}}]);
        assert!(save(&mut db, value).is_err());
        assert!(load(&db).unwrap().is_none());
    }
    fn configured() -> Value {
        let mut workspace = empty();
        workspace["profiles"] = json!([{"id":"p","name":"profile","revision":1,"config":{"permission":"read"},"skillNames":["custom"],"mcpServerIds":[],"connectorIds":["sky-one"]}]);
        workspace["connectors"] =
            json!([{"id":"sky-one","kind":"skywalking","config":{"addr":"https://one.invalid"}}]);
        workspace["skills"] = json!([{"name":"custom","description":"first","body":"first body","source":"custom","enabled":true}]);
        workspace
    }
    #[test]
    fn migration_backup_is_sealed_atomic_and_never_overwritten() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        db.execute_batch("CREATE TABLE app_settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);INSERT INTO app_settings VALUES('wecomBotSecret','\"old-secret\"'),('weixinBotToken','\"old-token\"'),('unrelatedApiKey','\"never-copy\"');").unwrap();
        let first = save(&mut db, configured()).unwrap();
        let (version,legacy,imported):(i64,String,String)=db.query_row("SELECT schema_version,legacy_settings_ciphertext,imported_document_ciphertext FROM im_workspace_migration_backup WHERE id=1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(version, 1);
        #[cfg(windows)]
        {
            assert!(legacy.starts_with("enc:v1:") && imported.starts_with("enc:v1:"));
            assert!(!legacy.contains("old-secret"));
        }
        let settings: Value =
            serde_json::from_str(&crate::secret_protect::unprotect_secret(&legacy).unwrap())
                .unwrap();
        assert_eq!(settings["wecomBotSecret"], "old-secret");
        assert_eq!(settings["weixinBotToken"], "old-token");
        assert!(settings.get("unrelatedApiKey").is_none());
        let initial: Value =
            serde_json::from_str(&crate::secret_protect::unprotect_secret(&imported).unwrap())
                .unwrap();
        assert_eq!(initial, first);
        db.execute(
            "UPDATE app_settings SET value='\"new-secret\"' WHERE key='wecomBotSecret'",
            [],
        )
        .unwrap();
        save(&mut db, first).unwrap();
        let later: String = db
            .query_row(
                "SELECT legacy_settings_ciphertext FROM im_workspace_migration_backup WHERE id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(later, legacy);
        assert!(save(&mut db, configured()).is_err());
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM im_workspace_migration_backup",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
    }
    #[test]
    fn failed_import_rolls_back_recovery_snapshot() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        db.execute_batch("CREATE TRIGGER reject_import BEFORE INSERT ON im_workspace BEGIN SELECT RAISE(ABORT,'fixture rejection');END;").unwrap();
        assert!(save(&mut db, configured()).is_err());
        assert!(load(&db).unwrap().is_none());
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM im_workspace_migration_backup",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }
    #[test]
    fn rejects_ambiguous_bound_connector_roles() {
        let mut workspace = configured();
        workspace["connectors"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"sky-two","kind":"skywalking","config":{}}));
        workspace["profiles"][0]["connectorIds"] = json!(["sky-one", "sky-two"]);
        assert!(validate(&workspace).is_err());
        workspace["connectors"] = json!([{"id":"biz-one","kind":"wecom-business","config":{}},{"id":"biz-two","kind":"wecom-business","config":{}}]);
        workspace["profiles"][0]["connectorIds"] = json!(["biz-one", "biz-two"]);
        assert!(validate(&workspace).is_err());
        workspace["connectors"] = json!([{"id":"n1","kind":"notification","config":{"service":"wecom"}},{"id":"n2","kind":"notification","config":{"service":"wecom"}},{"id":"n3","kind":"notification","config":{"service":"feishu"}}]);
        workspace["profiles"][0]["connectorIds"] = json!(["n1", "n2"]);
        assert!(validate(&workspace).is_err());
        workspace["profiles"][0]["connectorIds"] = json!(["n1", "n3"]);
        assert!(validate(&workspace).is_ok());
    }
    #[test]
    fn profile_revision_tracks_effective_resources_and_never_regresses() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        let first = save(&mut db, configured()).unwrap();
        let mut next = first.clone();
        next["profiles"][0]["config"]["permission"] = json!("workspace");
        let second = save(&mut db, next).unwrap();
        assert_eq!(second["profiles"][0]["revision"], 2);
        let mut next = second;
        next["profiles"][0]["revision"] = json!(0);
        next["connectors"][0]["config"]["addr"] = json!("https://two.invalid");
        let third = save(&mut db, next).unwrap();
        assert_eq!(third["profiles"][0]["revision"], 3);
        let mut next = third;
        next["skills"][0]["body"] = json!("changed body");
        next["profiles"][0]["revision"] = json!(4);
        let fourth = save(&mut db, next).unwrap();
        assert_eq!(fourth["profiles"][0]["revision"], 4);
        let mut next = fourth;
        next["profiles"][0]["revision"] = json!(0);
        next["accounts"] = json!([]);
        let unchanged = save(&mut db, next).unwrap();
        assert_eq!(unchanged["profiles"][0]["revision"], 4);
        let mut next = unchanged;
        next["profiles"][0]["mcpServerIds"] = json!(["selected-service"]);
        assert_eq!(save(&mut db, next).unwrap()["profiles"][0]["revision"], 5);
    }
    #[test]
    fn account_binding_epoch_changes_only_on_rebinding() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        let mut input = configured();
        let mut second_profile = input["profiles"][0].clone();
        second_profile["id"] = json!("q");
        input["profiles"]
            .as_array_mut()
            .unwrap()
            .push(second_profile);
        input["accounts"] =
            json!([{"id":"a","channel":"weixin","profileId":"p","credentials":{},"access":{}}]);
        let mut saved = save(&mut db, input).unwrap();
        let first = saved["accounts"][0]["bindingRevision"].as_u64().unwrap();
        saved["accounts"][0]["name"] = json!("renamed");
        let mut saved = save(&mut db, saved).unwrap();
        assert_eq!(saved["accounts"][0]["bindingRevision"], first);
        saved["accounts"][0]["profileId"] = json!("q");
        let mut saved = save(&mut db, saved).unwrap();
        let second = saved["accounts"][0]["bindingRevision"].as_u64().unwrap();
        assert!(second > first);
        saved["accounts"][0]["profileId"] = json!("p");
        let saved = save(&mut db, saved).unwrap();
        assert!(saved["accounts"][0]["bindingRevision"].as_u64().unwrap() > second);
    }
    #[test]
    fn preserves_dpapi_ciphertext_on_unrelated_save() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        let mut value = empty();
        value["connectors"] =
            json!([{"id":"c","kind":"wecom-business","config":{"corpSecret":"enc:v1:untouched"}}]);
        let saved = save(&mut db, value).unwrap();
        assert_eq!(
            saved["connectors"][0]["config"]["corpSecret"],
            "enc:v1:untouched"
        );
    }
}
