//! Explicit capability bindings for the desktop B1 tools.
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

pub(crate) const ID: &str = "desktop-b1";

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Binding {
    pub revision: u64,
    pub operator: String,
    pub skills: Vec<SkillBinding>,
    pub connector_ids: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillBinding {
    pub skill_id: String,
    pub version: String,
}

fn load(db: &Connection) -> Result<Binding, String> {
    let raw: Option<String> = db.query_row(
        "SELECT document FROM b1_desktop_binding WHERE id=1", [], |r| r.get(0)
    ).optional().map_err(|e| e.to_string())?;
    raw.map(|s| serde_json::from_str(&s).map_err(|e| e.to_string())).transpose().map(Option::unwrap_or_default)
}

fn validate(binding: &Binding, workspace: &Value) -> Result<(), String> {
    if binding.operator.len() > 256 || binding.operator.chars().any(char::is_control)
        || binding.skills.len() > 32 || binding.connector_ids.len() > 32 {
        return Err("桌面 B1 绑定配置无效。".into());
    }
    let packages = crate::skill_packages::packages(workspace)?;
    for skill in &binding.skills {
        if !packages.iter().any(|s| s.enabled && s.id == skill.skill_id && s.version == skill.version
            && matches!(s.name.as_str(), "steel-b1-e2e-test" | "steel-b1-prod-compensation" | "pmys-skywalking-logs")) {
            return Err("技能已停用或版本变化，请重新选择。".into());
        }
    }
    for id in &binding.connector_ids {
        if !workspace["connectors"].as_array().into_iter().flatten().any(|c| c["id"] == *id
            && c["enabled"] != false && c["config"]["enabled"] != false
            && matches!(c["kind"].as_str(), Some("b1-test" | "b1-production" | "skywalking"))) {
            return Err("连接器已停用或不存在。".into());
        }
    }
    let required_skills = ["steel-b1-e2e-test", "steel-b1-prod-compensation", "pmys-skywalking-logs"];
    if required_skills.iter().any(|name| !packages.iter().any(|skill| {
        skill.enabled && skill.name == *name && binding.skills.iter().any(|bound| bound.skill_id == skill.id && bound.version == skill.version)
    })) {
        return Err("桌面 B1 绑定必须同时包含测试、生产补偿和 SkyWalking 技能。".into());
    }
    let required_connectors = ["b1-test", "b1-production", "skywalking"];
    if required_connectors.iter().any(|kind| !workspace["connectors"].as_array().into_iter().flatten().any(|connector| {
        connector["kind"] == *kind && binding.connector_ids.iter().any(|id| connector["id"] == *id)
    })) {
        return Err("桌面 B1 绑定必须同时包含测试、生产和 SkyWalking 连接器。".into());
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn b1_desktop_binding_get(state: tauri::State<'_, crate::DbState>) -> Result<Binding, String> {
    let db = state.conn.lock().map_err(|e| e.to_string())?;
    load(&db)
}

#[tauri::command]
pub(crate) fn b1_desktop_binding_save(binding: Binding, state: tauri::State<'_, crate::DbState>) -> Result<Binding, String> {
    let db = state.conn.lock().map_err(|e| e.to_string())?;
    let old = load(&db)?;
    if old.revision != binding.revision { return Err("桌面绑定已变化，请刷新后重试。".into()); }
    let workspace = crate::im_workspace::load(&db)?.ok_or("请先导入技能和连接器。")?;
    validate(&binding, &workspace)?;
    let binding = Binding { revision: old.revision.checked_add(1).ok_or("绑定版本溢出")?, ..binding };
    let raw = serde_json::to_string(&binding).map_err(|e| e.to_string())?;
    db.execute("INSERT INTO b1_desktop_binding(id,document) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET document=excluded.document", params![raw])
        .map_err(|e| e.to_string())?;
    Ok(binding)
}

pub(crate) fn context(app: &AppHandle) -> Result<Option<Binding>, String> {
    let state = app.state::<crate::DbState>();
    let db = state.conn.lock().map_err(|e| e.to_string())?;
    let binding = load(&db)?;
    let Some(workspace) = crate::im_workspace::load(&db)? else { return Ok(None) };
    if binding.operator.is_empty() || binding.skills.is_empty() || binding.connector_ids.is_empty()
        || validate(&binding, &workspace).is_err() { return Ok(None); }
    Ok(Some(binding))
}

// Build a private authorization view; it is never persisted as an IM account.
pub(crate) fn workspace(db: &Connection, revision: u64, operator: &str) -> Result<Value, String> {
    let binding = load(db)?;
    let mut workspace = crate::im_workspace::load(db)?.ok_or("能力目录尚未初始化。")?;
    if binding.revision != revision || binding.operator != operator || operator.is_empty() {
        return Err("桌面 B1 授权已变更。".into());
    }
    validate(&binding, &workspace)?;
    let accounts = workspace["accounts"].as_array_mut().ok_or("账号目录不可用")?;
    if accounts.iter().any(|a| a["id"] == ID) { return Err("资源标识冲突。".into()); }
    accounts.push(json!({"id":ID,"enabled":true,"profileId":ID,"bindingRevision":revision}));
    let profiles = workspace["profiles"].as_array_mut().ok_or("方案目录不可用")?;
    if profiles.iter().any(|p| p["id"] == ID) { return Err("资源标识冲突。".into()); }
    profiles.push(json!({"id":ID,"revision":revision,"config":{"permission":"workspace"},
        "skillPackageBindings":binding.skills.iter().map(|s| json!({"skillId":s.skill_id,"version":s.version})).collect::<Vec<_>>(),
        "connectorIds":binding.connector_ids}));
    Ok(workspace)
}

pub(crate) fn offered(app: &AppHandle, binding: &Binding, writable: bool) -> Vec<&'static str> {
    let state = app.state::<crate::DbState>();
    let Ok(db) = state.conn.lock() else { return vec![] };
    let Ok(ws) = workspace(&db, binding.revision, &binding.operator) else { return vec![] };
    let Ok(skills) = crate::skill_packages::packages(&ws) else { return vec![] };
    let has_skill = |name: &str| skills.iter().any(|s| s.name == name && binding.skills.iter()
        .any(|b| b.skill_id == s.id && b.version == s.version));
    let has_connector = |kind: &str| ws["connectors"].as_array().into_iter().flatten()
        .any(|c| c["kind"] == kind && binding.connector_ids.iter().any(|id| c["id"] == *id));
    let mut names = vec![];
    if has_skill("steel-b1-e2e-test") && has_connector("b1-test") {
        names.push("b1_status");
        if writable { names.push("b1_test"); }
    }
    if has_skill("steel-b1-prod-compensation") && has_skill("pmys-skywalking-logs")
        && has_connector("b1-production") && has_connector("skywalking") {
        names.extend(["b1_preview", "b1_verify"]);
    }
    names
}

pub(crate) async fn call(
    app: &AppHandle, binding: &Binding, request: &str, user_text: &str,
    name: &str, args: &Value, writable: bool,
) -> Result<String, String> {
    if !offered(app, binding, writable).contains(&name) {
        return Err("桌面 B1 资源未绑定或授权已变化。".into());
    }
    let inbound = crate::im_b1::Inbound {
        account_id: ID, bot: ID, session: ID, user: &binding.operator,
        message_id: request, request_id: request, text: user_text,
        plain_private: true, arrived_ms: chrono::Utc::now().timestamp_millis(),
        previous_message_id: None,
    };
    crate::im_b1::agent_call(app, &inbound, ID, binding.revision, name, args).await
}
