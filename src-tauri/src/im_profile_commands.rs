//! Single-profile mutations share the authoritative workspace CAS.
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

fn load_expected(conn: &Connection, expected: u64) -> Result<Value, String> {
    let workspace = crate::im_workspace::load(conn)?.ok_or("IM 配置尚未初始化")?;
    if workspace["revision"].as_u64() != Some(expected) {
        return Err("IM_WORKSPACE_CONFLICT: 配置已更新，请重新加载后保存".into());
    }
    Ok(workspace)
}

fn save_one(
    conn: &mut Connection,
    mut profile: Value,
    expected: u64,
) -> Result<(Value, bool), String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let mut workspace = load_expected(&tx, expected)?;
    let id = profile["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("方案 ID 不能为空")?
        .to_string();
    let name = profile["name"].as_str().unwrap_or("").trim().to_string();
    if name.is_empty() {
        return Err("方案名称不能为空".into());
    }
    if !profile["config"].is_object() {
        return Err("方案配置无效".into());
    }
    let profiles = workspace["profiles"].as_array_mut().ok_or("方案列表无效")?;
    let index = profiles.iter().position(|item| item["id"] == id);
    let previous = index.map(|index| profiles[index].clone());
    if let Some(old) = &previous {
        let mut merged = old.as_object().cloned().ok_or("方案配置无效")?;
        merged.extend(profile.as_object().cloned().ok_or("方案配置无效")?);
        let mut config = old["config"].as_object().cloned().unwrap_or_default();
        config.extend(profile["config"].as_object().cloned().unwrap_or_default());
        merged.insert("config".into(), Value::Object(config));
        profile = Value::Object(merged);
        profile["revision"] = old["revision"].clone();
    } else {
        profile["revision"] = json!(1);
    }
    profile["name"] = json!(name);
    if let Some(jobs) = profile["config"].get("maxJobs") {
        if !jobs.as_u64().is_some_and(|n| (1..=32).contains(&n)) {
            return Err("并发上限须为 1–32 的整数".into());
        }
    }
    let changed = previous.as_ref().is_none_or(|old| {
        ["config", "skillNames", "skillPackageBindings", "mcpServerIds", "connectorIds"]
            .iter()
            .any(|key| old[key] != profile[key])
    });
    if let Some(index) = index {
        profiles[index] = profile;
    } else {
        profiles.push(profile);
    }
    let saved = crate::im_workspace::save_in_transaction(&tx, workspace)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok((saved, changed))
}

fn delete_one(conn: &mut Connection, id: &str, expected: u64) -> Result<Value, String> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let mut workspace = load_expected(&tx, expected)?;
    if workspace["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|account| account["profileId"] == id)
    {
        return Err("方案仍被机器人使用，请先调整绑定".into());
    }
    let profiles = workspace["profiles"].as_array_mut().ok_or("方案列表无效")?;
    if !profiles.iter().any(|profile| profile["id"] == id) {
        return Err("方案不存在".into());
    }
    profiles.retain(|profile| profile["id"] != id);
    let saved = crate::im_workspace::save_in_transaction(&tx, workspace)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(saved)
}

async fn application(app: &tauri::AppHandle, id: &str) -> Value {
    match crate::im_runtime::refresh_profiles(app, &[id.into()]).await {
        Ok(result) => serde_json::to_value(result).unwrap_or_else(|_| json!({"applied":[],"failed":[{"id":"","message":"运行更新结果读取失败，请重试应用"}],"notRunning":[]})),
        Err(_) => json!({"applied":[],"failed":[{"id":"","message":"方案已保存，运行配置更新失败，请重试应用"}],"notRunning":[]}),
    }
}

#[tauri::command]
pub async fn im_profile_save(
    app: tauri::AppHandle,
    profile: Value,
    expected_revision: u64,
) -> Result<Value, String> {
    let id = profile["id"].as_str().unwrap_or("").to_string();
    let (workspace, changed) = {
        let state = app.state::<crate::DbState>();
        let mut conn = state.conn.lock().map_err(|e| e.to_string())?;
        save_one(&mut conn, profile, expected_revision)?
    };
    let _ = app.emit("im-profiles-changed", &workspace["revision"]);
    let result = if changed {
        application(&app, &id).await
    } else {
        json!({"applied":[],"failed":[],"notRunning":[]})
    };
    Ok(json!({"workspace":workspace,"application":result}))
}

#[tauri::command]
pub async fn im_profile_apply(
    app: tauri::AppHandle,
    profile_id: String,
    expected_revision: u64,
) -> Result<Value, String> {
    let workspace = {
        let state = app.state::<crate::DbState>();
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        load_expected(&conn, expected_revision)?
    };
    if !workspace["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|profile| profile["id"] == profile_id)
    {
        return Err("方案不存在".into());
    }
    let result = application(&app, &profile_id).await;
    Ok(json!({"workspace":workspace,"application":result}))
}

#[tauri::command]
pub fn im_profile_delete(
    app: tauri::AppHandle,
    profile_id: String,
    expected_revision: u64,
) -> Result<Value, String> {
    let state = app.state::<crate::DbState>();
    let workspace = delete_one(
        &mut *state.conn.lock().map_err(|e| e.to_string())?,
        &profile_id,
        expected_revision,
    )?;
    let _ = app.emit("im-profiles-changed", &workspace["revision"]);
    Ok(workspace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn db() -> (rusqlite::Connection, serde_json::Value) {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::im_workspace::init(&conn).unwrap();
        let workspace = crate::im_workspace::save(&mut conn, json!({"schemaVersion":1,"revision":0,"accounts":[],"profiles":[{"id":"p","name":"old","revision":1,"config":{"engine":"dsh","permission":"read","futureOption":true},"skillNames":[],"connectorIds":[],"mcpServerIds":[],"futureField":"keep"},{"id":"other","name":"other","revision":1,"config":{},"skillNames":[],"connectorIds":[],"mcpServerIds":[]}],"skills":[],"connectors":[]})).unwrap();
        (conn, workspace)
    }
    #[test]
    fn profile_save_merges_unknowns_and_rename_does_not_advance_runtime_revision() {
        let (mut conn, workspace) = db();
        let mut profile = workspace["profiles"][0].clone();
        profile["name"] = json!(" renamed ");
        profile.as_object_mut().unwrap().remove("futureField");
        profile["config"]
            .as_object_mut()
            .unwrap()
            .remove("futureOption");
        let (saved, changed) = save_one(&mut conn, profile, 1).unwrap();
        assert!(!changed);
        assert_eq!(saved["profiles"][0]["name"], "renamed");
        assert_eq!(saved["profiles"][0]["revision"], 1);
        assert_eq!(saved["profiles"][0]["futureField"], "keep");
        assert_eq!(saved["profiles"][0]["config"]["futureOption"], true);
        assert_eq!(saved["profiles"][1], workspace["profiles"][1]);
        assert!(save_one(&mut conn, saved["profiles"][0].clone(), 1)
            .unwrap_err()
            .contains("CONFLICT"));
        assert_eq!(crate::im_workspace::load(&conn).unwrap().unwrap(), saved);
    }
    #[test]
    fn config_change_advances_revision_and_delete_rejects_bound_profile() {
        let (mut conn, workspace) = db();
        let mut profile = workspace["profiles"][0].clone();
        profile["config"]["maxJobs"] = json!(12);
        let (saved, changed) = save_one(&mut conn, profile, 1).unwrap();
        assert!(changed);
        assert_eq!(saved["profiles"][0]["revision"], 2);
        let mut bound = saved.clone();
        bound["accounts"] =
            json!([{"id":"a","channel":"weixin","profileId":"p","credentials":{},"access":{}}]);
        let bound = crate::im_workspace::save(&mut conn, bound).unwrap();
        assert!(delete_one(&mut conn, "p", bound["revision"].as_u64().unwrap()).is_err());
        assert_eq!(crate::im_workspace::load(&conn).unwrap().unwrap(), bound);
        let removed = delete_one(&mut conn, "other", bound["revision"].as_u64().unwrap()).unwrap();
        assert_eq!(removed["profiles"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn invalid_jobs_and_stale_delete_leave_database_unchanged() {
        let (mut conn, workspace) = db();
        let mut profile = workspace["profiles"][0].clone();
        profile["config"]["maxJobs"] = json!(0);
        assert!(save_one(&mut conn, profile, 1).is_err());
        assert!(delete_one(&mut conn, "p", 0)
            .unwrap_err()
            .contains("CONFLICT"));
        assert_eq!(
            crate::im_workspace::load(&conn).unwrap().unwrap(),
            workspace
        );
    }
}
