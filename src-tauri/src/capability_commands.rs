//! One versioned mutation boundary for the existing shared capability stores.
use crate::skill_packages;
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tauri::{Emitter, Manager};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityMutation {
    pub kind: String,
    pub id: String,
    pub expected_revision: u64,
    pub resource: Option<Value>,
    pub expected_updated_at: Option<String>,
    pub expected_fingerprint: Option<String>,
    #[serde(default)]
    pub detach: bool,
    pub workspace_path: Option<String>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}
fn contains(value: &Value, key: &str, id: &str) -> bool {
    value[key]
        .as_array()
        .is_some_and(|values| values.iter().any(|v| v.as_str() == Some(id)))
}
fn route_id(id: &str) -> String {
    url::form_urlencoded::byte_serialize(id.as_bytes()).collect()
}

/// Resolve symbolic package sources before scanning them. The bundled B1
/// package is exposed to the UI as "builtin:b1" in both dev and packaged runs.
fn resolve_skill_package_source(app: &tauri::AppHandle, source: &str) -> Result<String, String> {
    if source != "builtin:b1" {
        return Ok(source.to_owned());
    }
    let installed = app
        .path()
        .resource_dir()
        .map_err(|error| error.to_string())?
        .join("resources/b1-skills");
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/b1-skills");
    let path = if installed.is_dir() {
        installed
    } else if cfg!(debug_assertions) && dev.is_dir() {
        dev
    } else {
        return Err("内置 B1 技能包不存在。".into());
    };
    Ok(path.to_string_lossy().into_owned())
}

fn im_resource_route(profile_id: &str, kind: &str) -> String {
    format!("im-bots?view=profiles&profile={}&pane=resources&kind={kind}", route_id(profile_id))
}
fn schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS capability_checks(kind TEXT NOT NULL,id TEXT NOT NULL,document TEXT NOT NULL,PRIMARY KEY(kind,id));").map_err(|e| e.to_string())
}
fn table_exists(conn: &Connection, name: &str) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [name],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}
fn json_rows(conn: &Connection, table: &str, column: &str) -> Result<Vec<Value>, String> {
    if !table_exists(conn, table)? {
        return Ok(vec![]);
    }
    // Both identifiers are constants supplied only by this module.
    let mut statement = conn
        .prepare(&format!("SELECT {column} FROM {table}"))
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.map(|row| {
        serde_json::from_str(&row.map_err(|e| e.to_string())?)
            .map_err(|_| format!("{table} 配置损坏，请先修复原记录"))
    })
    .collect()
}
fn mcp_rows(conn: &Connection) -> Result<Vec<Value>, String> {
    let mut statement = conn.prepare("SELECT id,name,command,args,enabled,created_at,updated_at FROM mcp_servers ORDER BY created_at,id").map_err(|e|e.to_string())?;
    let rows = statement.query_map([],|r| Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"command":r.get::<_,String>(2)?,"args":r.get::<_,String>(3)?,"enabled":r.get::<_,i64>(4)? !=0,"createdAt":r.get::<_,String>(5)?,"updatedAt":r.get::<_,String>(6)?}))).map_err(|e|e.to_string())?;
    rows.map(|r| r.map_err(|e| e.to_string())).collect()
}
fn settings(conn: &Connection) -> Result<Value, String> {
    let mut result = serde_json::Map::new();
    if table_exists(conn, "app_settings")? {
        let mut statement = conn
            .prepare("SELECT key,value FROM app_settings")
            .map_err(|e| e.to_string())?;
        for row in statement
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
        {
            let (key, raw) = row.map_err(|e| e.to_string())?;
            if let Ok(value) = serde_json::from_str(&raw) {
                result.insert(key, value);
            }
        }
    }
    Ok(Value::Object(result))
}
fn fingerprint(resource: &Value) -> String {
    if let Some(version) = resource["version"]
        .as_str()
        .filter(|_| text(resource, "id").starts_with("package-"))
    {
        return version.to_owned();
    }
    fn canonical(value: &Value) -> Value {
        match value {
            Value::Object(map) => Value::Object(
                map.iter()
                    .filter(|(key, _)| !matches!(key.as_str(), "createdAt" | "updatedAt"))
                    .map(|(key, value)| (key.clone(), canonical(value)))
                    .collect(),
            ),
            Value::Array(values) => Value::Array(values.iter().map(canonical).collect()),
            _ => value.clone(),
        }
    }
    canonical(resource).to_string()
}
fn resource<'a>(snapshot: &'a Value, kind: &str, id: &str) -> Option<&'a Value> {
    if kind == "skill" {
        if let Some(package) = snapshot["skillPackages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|package| package["id"] == id)
        {
            return Some(package);
        }
    }
    let (values, key) = match kind {
        "skill" => (&snapshot["skills"], "name"),
        "connector" => (&snapshot["workspace"]["connectors"], "id"),
        "mcp" => (&snapshot["mcpServers"], "id"),
        _ => return None,
    };
    values
        .as_array()?
        .iter()
        .find(|v| v[key].as_str() == Some(id))
        .or_else(|| {
            (kind == "skill")
                .then(|| {
                    snapshot["workspace"]["skills"]
                        .as_array()?
                        .iter()
                        .find(|v| v["name"].as_str() == Some(id))
                })
                .flatten()
        })
}
fn add_usage(usages: &mut BTreeMap<String, Vec<Value>>, key: String, usage: Value) {
    let rows = usages.entry(key).or_default();
    if !rows
        .iter()
        .any(|u| u["kind"] == usage["kind"] && u["id"] == usage["id"])
    {
        rows.push(usage);
    }
}
fn usages(
    conn: &Connection,
    workspace: &Value,
    skills: &[Value],
    servers: &[Value],
    _workspace_path: Option<&str>,
) -> Result<BTreeMap<String, Vec<Value>>, String> {
    let mut result = BTreeMap::new();
    let profiles = workspace["profiles"].as_array().ok_or("能力方案配置损坏")?;
    let accounts = workspace["accounts"].as_array().ok_or("BOT 配置损坏")?;
    let grants = json_rows(conn, "im_mcp_grants", "document")?;
    for profile in profiles {
        let profile_id = text(profile, "id");
        for id in profile["skillPackageBindings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|binding| binding["skillId"].as_str())
        {
            let key = format!("skill:{id}");
            let route = im_resource_route(profile_id, "skill");
            add_usage(
                &mut result,
                key.clone(),
                json!({
                    "kind":"profile","id":profile_id,"name":profile["name"],"route":route,"detail":"能力方案引用"
                }),
            );
            for account in accounts
                .iter()
                .filter(|account| account["profileId"] == profile_id)
            {
                add_usage(
                    &mut result,
                    key.clone(),
                    json!({
                        "kind":"bot","id":account["id"],"name":account["name"],"route":route,"detail":profile["name"]
                    }),
                );
            }
        }
        for (kind, field) in [
            ("skill", "skillNames"),
            ("connector", "connectorIds"),
            ("mcp", "mcpServerIds"),
        ] {
            for id in profile[field]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let key = format!("{kind}:{id}");
                let route = im_resource_route(profile_id, kind);
                add_usage(
                    &mut result,
                    key.clone(),
                    json!({"kind":"profile","id":profile_id,"name":profile["name"],"route":route,"detail":"能力方案引用"}),
                );
                for account in accounts
                    .iter()
                    .filter(|account| account["profileId"] == profile_id)
                {
                    add_usage(
                        &mut result,
                        key.clone(),
                        json!({"kind":"bot","id":account["id"],"name":account["name"],"route":route,"detail":profile["name"]}),
                    );
                }
                if kind == "skill" {
                    for grant in grants.iter().filter(|g| {
                        g["revokedAt"].is_null()
                            && contains(g, "profileIds", profile_id)
                            && ["skills_list", "task_start", "reverse_doc_start"]
                                .iter()
                                .any(|tool| contains(g, "tools", tool))
                    }) {
                        add_usage(
                            &mut result,
                            key.clone(),
                            json!({"kind":"grant","id":grant["id"],"name":grant["name"],"route":"capability-center?view=grants","detail":profile["name"]}),
                        );
                    }
                }
            }
        }
    }
    for grant in grants.iter().filter(|g| g["revokedAt"].is_null()) {
        for id in grant["connectorIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            add_usage(
                &mut result,
                format!("connector:{id}"),
                json!({"kind":"grant","id":grant["id"],"name":grant["name"],"route":"capability-center?view=grants","detail":"显式连接器授权"}),
            );
        }
    }
    let settings = settings(conn)?;
    if settings["agentMcpEnabled"] != false {
        for server in servers.iter().filter(|s| {
            s["enabled"] == true && !text(s, "name").is_empty() && !text(s, "command").is_empty()
        }) {
            add_usage(
                &mut result,
                format!("mcp:{}", text(server, "id")),
                json!({"kind":"tianji","id":"ai-hub","name":"天玑","route":"settings/tianji","detail":"桌面会话 MCP"}),
            );
        }
    }
    for skill in skills.iter().filter(|s| s["enabled"] == true) {
        add_usage(
            &mut result,
            format!("skill:{}", text(skill, "name")),
            json!({"kind":"tianji","id":"ai-hub","name":"天玑","route":"settings/tianji","detail":"当前作用域索引可选用；不表示已执行"}),
        );
    }
    for project in json_rows(conn, "reverse_doc_projects", "data")?
        .iter()
        .filter(|p| p["removed"] != true)
    {
        let config = &project["config"];
        let name = if text(config, "docSkill").trim().is_empty() {
            "reverse-doc"
        } else {
            text(config, "docSkill")
        };
        add_usage(
            &mut result,
            format!("skill:{name}"),
            json!({"kind":"reverseDoc","id":config["id"],"name":config["name"],"route":format!("reverse-docs?project={}",route_id(text(config,"id"))),"detail":"文档技能"}),
        );
        if config["mcpEnabled"] != false {
            for server in servers.iter().filter(|s| {
                s["enabled"] == true
                    && config["mcpServerIds"]
                        .as_array()
                        .is_none_or(|ids| ids.contains(&s["id"]))
                    && !text(s, "name").is_empty()
                    && !text(s, "command").is_empty()
            }) {
                add_usage(
                    &mut result,
                    format!("mcp:{}", text(server, "id")),
                    json!({"kind":"reverseDoc","id":config["id"],"name":config["name"],"route":format!("reverse-docs?project={}",route_id(text(config,"id"))),"detail":"项目已启用 MCP"}),
                );
            }
        }
    }
    Ok(result)
}
fn snapshot(conn: &Connection, workspace_path: Option<&str>) -> Result<Value, String> {
    schema(conn)?;
    if let Some(path) = workspace_path.filter(|p| !p.trim().is_empty()) {
        if !Path::new(path).is_absolute() || !Path::new(path).is_dir() {
            return Err("技能工作区必须是已存在的绝对目录".into());
        }
    }
    let workspace =
        crate::im_workspace::load(conn)?.ok_or("IM_WORKSPACE_MISSING: 请先完成原配置初始化")?;
    let mut skills: BTreeMap<String, Value> = BTreeMap::new();
    for skill in crate::im_services::list_skills(Some(&workspace), workspace_path) {
        skills.insert(
            skill.name.clone(),
            serde_json::to_value(skill).map_err(|e| e.to_string())?,
        );
    }
    if workspace_path.is_none_or(|path| path.trim().is_empty()) {
        let mut roots: BTreeSet<String> = workspace["profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["config"]["repoPath"].as_str())
            .filter(|p| !p.trim().is_empty())
            .map(str::to_string)
            .collect();
        for project in json_rows(conn, "reverse_doc_projects", "data")?
            .iter()
            .filter(|p| p["removed"] != true)
        {
            let config = &project["config"];
            let root = if text(config, "workspacePath").trim().is_empty() {
                text(config, "repoPath")
            } else {
                text(config, "workspacePath")
            };
            if !root.is_empty() {
                roots.insert(root.into());
            }
        }
        for root in roots {
            for skill in crate::im_services::list_skills(Some(&workspace), Some(&root)) {
                if skill.source == "project" {
                    skills
                        .entry(skill.name.clone())
                        .or_insert(serde_json::to_value(skill).map_err(|e| e.to_string())?);
                }
            }
        }
    }
    let skills: Vec<_> = skills.into_values().collect();
    let servers = mcp_rows(conn)?;
    let usages = usages(conn, &workspace, &skills, &servers, workspace_path)?;
    let missing_skill_paths: Vec<_> = workspace["skills"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| matches!(text(s, "source"), "project" | "global"))
        .filter_map(|s| s["path"].as_str())
        .filter(|path| !Path::new(path).is_file())
        .collect();
    let skill_packages = skill_packages::summarize(&workspace)?;
    let mut result = json!({
        "workspace":workspace,"skills":skills,"mcpServers":servers,"usages":usages,
        "checks":[],"missingSkillPaths":missing_skill_paths,
        "skillPackages":skill_packages,
        "reverseDocBuiltinTools":crate::reverse_doc::research::builtin_catalog(),
    });
    let checks = json_rows(conn, "capability_checks", "document")?
        .into_iter()
        .filter(|check| {
            resource(&result, text(check, "kind"), text(check, "id")).is_some_and(|r| {
                fingerprint(r) == text(check, "fingerprint")
                    && !(check["ok"] == true && r["missing"] == true)
                    && !(check["ok"] == true
                        && matches!(text(r, "source"), "project" | "global")
                        && !r["path"]
                            .as_str()
                            .is_some_and(|path| Path::new(path).is_file()))
            })
        })
        .collect::<Vec<_>>();
    result["checks"] = json!(checks);
    Ok(result)
}

fn mutate(
    conn: &mut Connection,
    req: &CapabilityMutation,
    deleting: bool,
) -> Result<(Value, Vec<String>), String> {
    if !matches!(req.kind.as_str(), "skill" | "connector" | "mcp")
        || req.id.trim().is_empty()
        || req.id.len() > 160
        || req.id.chars().any(char::is_control)
    {
        return Err("能力类型或资源 ID 无效".into());
    }
    schema(conn)?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let before = snapshot(&tx, req.workspace_path.as_deref())?;
    let mut workspace = before["workspace"].clone();
    if workspace["revision"].as_u64() != Some(req.expected_revision) {
        return Err("IM_WORKSPACE_CONFLICT: 配置已更新，请重新加载后保存".into());
    }
    let current = resource(&before, &req.kind, &req.id).cloned();
    if req.kind == "skill"
        && current
            .as_ref()
            .is_some_and(|skill| skill["version"].is_string())
    {
        return Err("请通过目录技能管理入口更新或删除目录技能".into());
    }
    if deleting && current.is_none() {
        return Err("能力资源不存在，请重新加载".into());
    }
    if let Some(expected) = req.expected_fingerprint.as_deref() {
        if current
            .as_ref()
            .is_none_or(|resource| fingerprint(resource) != expected)
        {
            return Err(
                "CAPABILITY_CONFLICT: 能力来源已在其它窗口或编辑器中更新，请重新加载".into(),
            );
        }
    }
    if req.kind == "skill"
        && current
            .as_ref()
            .is_some_and(|skill| matches!(text(skill, "source"), "project" | "global"))
        && req.expected_fingerprint.is_none()
    {
        return Err("CAPABILITY_CONFLICT: 文件技能缺少原始指纹，请重新加载后保存".into());
    }
    if req.kind == "mcp" {
        if let Some(old) = &current {
            if req.expected_updated_at.as_deref() != old["updatedAt"].as_str() {
                return Err("CAPABILITY_CONFLICT: MCP 配置已更新，请重新加载后保存".into());
            }
        } else if req.expected_updated_at.is_some() {
            return Err("CAPABILITY_CONFLICT: MCP 记录已移除，请重新加载".into());
        }
    }
    let usage = before["usages"][format!("{}:{}", req.kind, req.id)]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if deleting && !req.detach && !usage.is_empty() {
        return Err(format!(
            "CAPABILITY_IN_USE: 该资源有 {} 项使用关系，请确认解绑后删除",
            usage.len()
        ));
    }
    let field = match req.kind.as_str() {
        "skill" => "skillNames",
        "connector" => "connectorIds",
        _ => "mcpServerIds",
    };
    let affected: BTreeSet<String> = workspace["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| contains(p, field, &req.id))
        .filter_map(|p| p["id"].as_str().map(str::to_string))
        .collect();
    let mut file_edit = None;
    if deleting {
        if req.kind == "skill" && current.as_ref().is_some_and(|s| s["source"] != "custom") {
            return Err("只能删除自定义技能；内置和文件技能可以停用".into());
        }
        let table = if req.kind == "connector" {
            "connectors"
        } else {
            "skills"
        };
        let key = if req.kind == "skill" { "name" } else { "id" };
        if req.kind == "mcp" {
            tx.execute("DELETE FROM mcp_servers WHERE id=?1", [&req.id])
                .map_err(|e| e.to_string())?;
        } else {
            workspace[table]
                .as_array_mut()
                .ok_or("资源配置损坏")?
                .retain(|v| v[key].as_str() != Some(&req.id));
        }
        for profile in workspace["profiles"]
            .as_array_mut()
            .ok_or("能力方案配置损坏")?
        {
            if let Some(ids) = profile[field].as_array_mut() {
                ids.retain(|v| v.as_str() != Some(&req.id));
            }
        }
        if req.kind == "connector" {
            for mut grant in json_rows(&tx, "im_mcp_grants", "document")? {
                if let Some(ids) = grant["connectorIds"].as_array_mut() {
                    ids.retain(|v| v.as_str() != Some(&req.id));
                }
                tx.execute(
                    "UPDATE im_mcp_grants SET document=?2 WHERE id=?1",
                    params![text(&grant, "id"), grant.to_string()],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if matches!(req.kind.as_str(), "skill" | "mcp") {
            for mut project in json_rows(&tx, "reverse_doc_projects", "data")? {
                if req.kind == "mcp" && contains(&project["config"], field, &req.id) {
                    if let Some(ids) = project["config"][field].as_array_mut() {
                        ids.retain(|v| v.as_str() != Some(&req.id));
                    }
                } else if req.kind == "skill" && project["config"]["docSkill"] == req.id {
                    project["config"]["docSkill"] = json!("reverse-doc");
                } else {
                    continue;
                }
                tx.execute(
                    "UPDATE reverse_doc_projects SET data=?2 WHERE id=?1",
                    params![text(&project["config"], "id"), project.to_string()],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    } else {
        let mut value = req.resource.clone().ok_or("缺少待保存的能力资源")?;
        if req.kind == "mcp" {
            if value["id"] != req.id || value["enabled"].as_bool().is_none() {
                return Err("MCP 资源 ID 或启用状态无效".into());
            }
            for field in ["name", "command", "args"] {
                if value[field]
                    .as_str()
                    .is_none_or(|s| s.len() > 32_000 || s.contains(['\n', '\r', '\0']))
                {
                    return Err("MCP 配置字段无效或过长".into());
                }
            }
            if text(&value, "name").is_empty()
                || crate::mcp::sanitize_name(text(&value, "name")).is_empty()
            {
                return Err("MCP 名称至少需要一个英文字母或数字".into());
            }
            if before["mcpServers"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|server| {
                    server["id"] != req.id
                        && crate::mcp::sanitize_name(text(server, "name"))
                            == crate::mcp::sanitize_name(text(&value, "name"))
                })
            {
                return Err("MCP 工具命名与已有服务冲突".into());
            }
            let created = current
                .as_ref()
                .map(|s| text(s, "createdAt").to_string())
                .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
            let updated = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
            tx.execute("INSERT INTO mcp_servers(id,name,command,args,enabled,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(id) DO UPDATE SET name=excluded.name,command=excluded.command,args=excluded.args,enabled=excluded.enabled,updated_at=excluded.updated_at",params![req.id,text(&value,"name"),text(&value,"command"),text(&value,"args"),i64::from(value["enabled"]==true),created,updated]).map_err(|e|e.to_string())?;
        } else if req.kind == "connector" {
            if value["id"] != req.id || !value["config"].is_object() {
                return Err("连接器资源 ID 或配置无效".into());
            }
            if let Some(old) = &current {
                if old["kind"] != value["kind"] {
                    return Err("连接器类型不可更改，请新建资源".into());
                }
                // Omitted secret = keep, empty string = clear, replacement = seal.
                for key in ["header", "reportHeader", "uploadHeader", "corpSecret", "url"] {
                    if value["config"].get(key).is_none() {
                        if let Some(secret) = old["config"].get(key) {
                            value["config"][key] = secret.clone();
                        }
                    }
                }
            }
            for key in ["header", "reportHeader", "uploadHeader", "corpSecret", "url"] {
                if value["config"].get(key).is_some_and(|v| !v.is_string()) {
                    return Err("密钥操作必须是保留原值、新文本或空字符串".into());
                }
            }
            if value["kind"] == "b1-production" {
                let enabled = crate::im_connector_route::enabled(&value);
                let requested = enabled && value["config"]["sendEnabled"] == true;
                let config = value["config"].as_object_mut().ok_or("生产连接器配置无效")?;
                config.remove("sendHost");
                if !enabled {
                    config.insert("sendEnabled".into(), false.into());
                }
                if requested {
                    let host = crate::im_workspace::installation_host().ok_or("无法识别本机，生产发送保持关闭")?;
                    config.insert("sendHost".into(), host.into());
                }
            }
            let values = workspace["connectors"]
                .as_array_mut()
                .ok_or("连接器配置损坏")?;
            if let Some(old) = values.iter_mut().find(|c| c["id"] == req.id) {
                *old = value;
            } else {
                values.push(value);
            }
        } else {
            let mut skill: crate::im_services::ImSkill =
                serde_json::from_value(value).map_err(|_| "技能结构无效")?;
            if skill.name != req.id
                || !crate::im_workspace::skill_name_valid(&skill.name)
                || skill.body.len() > 128_000
            {
                return Err("技能名称无效或正文超过 128KB".into());
            }
            if let Some(old) = &current {
                if old["source"] != skill.source {
                    return Err("技能来源不可更改，请复制为新技能".into());
                }
            } else if skill.source != "custom" {
                return Err("只能新建自定义技能".into());
            }
            if skill.source == "builtin" {
                let old = current.as_ref().ok_or("内置技能不存在")?;
                if old["body"] != skill.body
                    || old["description"] != skill.description
                    || old["allowedTools"] != json!(skill.allowed_tools)
                {
                    return Err("内置技能正文只读，请复制后编辑".into());
                }
            } else if matches!(skill.source.as_str(), "project" | "global") {
                let old = current.as_ref().ok_or("技能未发现，请重新加载")?;
                if old["path"] != json!(skill.path) {
                    return Err("技能原始路径不可更改".into());
                }
                if old["body"] != skill.body
                    || old["description"] != skill.description
                    || old["allowedTools"] != json!(skill.allowed_tools)
                {
                    file_edit = Some(skill.clone());
                }
            } else if skill.source != "custom" {
                return Err("未知技能来源".into());
            }
            if skill.source == "custom" {
                skill.path = None;
            }
            let raw = serde_json::to_value(skill).map_err(|e| e.to_string())?;
            let values = workspace["skills"].as_array_mut().ok_or("技能配置损坏")?;
            if let Some(old) = values.iter_mut().find(|s| s["name"] == req.id) {
                *old = raw;
            } else {
                values.push(raw);
            }
        }
    }
    // MCP rows live outside workspace, so advance their dependent profile
    // revisions explicitly; workspace save computes the remaining resource deltas.
    if req.kind == "mcp" {
        for profile in workspace["profiles"]
            .as_array_mut()
            .ok_or("能力方案配置损坏")?
        {
            if affected.contains(text(profile, "id")) {
                profile["revision"] = json!(profile["revision"]
                    .as_u64()
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or("能力方案版本超出范围")?);
            }
        }
    }
    crate::im_workspace::save_in_transaction(&tx, workspace.clone())?;
    tx.execute(
        "DELETE FROM capability_checks WHERE kind=?1 AND id=?2",
        params![req.kind, req.id],
    )
    .map_err(|e| e.to_string())?;
    let mut restore = None;
    if let Some(skill) = file_edit {
        let path = skill.path.as_deref().ok_or("技能缺少来源路径")?;
        let original = std::fs::read(path).map_err(|_| "技能原文件不可读")?;
        let path = path.to_string();
        let saved = match crate::im_services::save_file_skill_in_scope(
            skill,
            &workspace,
            req.workspace_path.as_deref(),
        ) {
            Ok(saved) => saved,
            Err(message) => {
                // Even a failed filesystem write may have truncated the file.
                // Restore only the verified original path, never a draft path.
                if std::fs::read(&path).ok().as_deref() != Some(original.as_slice()) {
                    std::fs::write(&path, &original)
                        .map_err(|_| "技能写入失败且原文恢复失败，请检查源文件")?;
                }
                return Err(message);
            }
        };
        restore = Some((saved.path.ok_or("技能保存路径缺失")?, original));
    }
    if let Err(error) = tx.commit() {
        if let Some((path, original)) = restore {
            std::fs::write(path, original)
                .map_err(|_| "数据库提交失败且技能源文件恢复失败，请检查原文件")?;
        }
        return Err(error.to_string());
    }
    Ok((
        snapshot(conn, req.workspace_path.as_deref())?,
        affected.into_iter().collect(),
    ))
}

#[tauri::command]
pub fn capability_snapshot(
    app: tauri::AppHandle,
    workspace_path: Option<String>,
) -> Result<Value, String> {
    let state = app.state::<crate::DbState>();
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    snapshot(&conn, workspace_path.as_deref())
}

async fn mutation_command(
    app: tauri::AppHandle,
    req: CapabilityMutation,
    deleting: bool,
) -> Result<Value, String> {
    let (snapshot, affected) = {
        let state = app.state::<crate::DbState>();
        let mut conn = state.conn.lock().map_err(|e| e.to_string())?;
        mutate(&mut conn, &req, deleting)?
    };
    publish_mutation(app, snapshot, affected).await
}

async fn publish_mutation(
    app: tauri::AppHandle,
    snapshot: Value,
    affected: Vec<String>,
) -> Result<Value, String> {
    // Other webviews keep their own stores; publish only after the authoritative
    // resource transaction has committed so they reload the same revision.
    let _ = app.emit(
        "capability-resources-changed",
        &snapshot["workspace"]["revision"],
    );
    let application = match crate::im_runtime::refresh_profiles(&app, &affected).await {
        Ok(result) => serde_json::to_value(result).map_err(|e| e.to_string())?,
        Err(_) => {
            json!({"applied":[],"notRunning":[],"failed":snapshot["workspace"]["accounts"].as_array().into_iter().flatten().filter(|a|affected.iter().any(|p|a["profileId"]==p.as_str())).map(|a|json!({"id":a["id"],"message":"能力已保存，运行状态读取失败，请刷新 BOT 运行记录"})).collect::<Vec<_>>()})
        }
    };
    Ok(json!({"snapshot":snapshot,"application":application}))
}
#[tauri::command]
pub async fn capability_save(
    app: tauri::AppHandle,
    req: CapabilityMutation,
) -> Result<Value, String> {
    mutation_command(app, req, false).await
}
#[tauri::command]
pub async fn capability_delete(
    app: tauri::AppHandle,
    req: CapabilityMutation,
) -> Result<Value, String> {
    mutation_command(app, req, true).await
}

#[tauri::command]
pub async fn capability_skill_package_preview(
    app: tauri::AppHandle,
    source_path: String,
) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || {
        let source_path = resolve_skill_package_source(&app, &source_path)?;
        let import = skill_packages::scan(&source_path)?;
        let state = app.state::<crate::DbState>();
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        let workspace =
            crate::im_workspace::load(&conn)?.ok_or("IM_WORKSPACE_MISSING: 请先初始化原配置")?;
        import.preview(&workspace)
    })
    .await
    .map_err(|_| "目录技能预览未完成")?
}

#[tauri::command]
pub async fn capability_skill_package_install(
    app: tauri::AppHandle,
    req: skill_packages::InstallRequest,
) -> Result<Value, String> {
    let handle = app.clone();
    let (snapshot, affected) = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let source_path = resolve_skill_package_source(&handle, &req.source_path)?;
        let mut req = req;
        // Stage and record the same resolved directory that was scanned. The
        // package fingerprint is still pinned by skill_packages::install.
        req.source_path = source_path.clone();
        let import = skill_packages::scan(&source_path)?;
        let state = handle.state::<crate::DbState>();
        let mut conn = state.conn.lock().map_err(|e| e.to_string())?;
        if let Some(path) = req
            .workspace_path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
        {
            if !Path::new(path).is_absolute() || !Path::new(path).is_dir() {
                return Err("技能工作区必须是已存在的绝对目录".into());
            }
        }
        let affected = skill_packages::install(&mut conn, &req, import)?;
        Ok((snapshot(&conn, req.workspace_path.as_deref())?, affected))
    })
    .await
    .map_err(|_| "目录技能导入未完成")??;
    publish_mutation(app, snapshot, affected).await
}

#[tauri::command]
pub async fn capability_skill_package_update(
    app: tauri::AppHandle,
    req: skill_packages::UpdateRequest,
) -> Result<Value, String> {
    let handle = app.clone();
    let (snapshot, affected) = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let state = handle.state::<crate::DbState>();
        let mut conn = state.conn.lock().map_err(|e| e.to_string())?;
        if let Some(path) = req
            .workspace_path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
        {
            if !Path::new(path).is_absolute() || !Path::new(path).is_dir() {
                return Err("技能工作区必须是已存在的绝对目录".into());
            }
        }
        let affected = skill_packages::update(&mut conn, &req)?;
        Ok((snapshot(&conn, req.workspace_path.as_deref())?, affected))
    })
    .await
    .map_err(|_| "目录技能更新未完成")??;
    publish_mutation(app, snapshot, affected).await
}

#[tauri::command]
pub async fn capability_skill_package_read(
    app: tauri::AppHandle,
    id: String,
    version: String,
    path: String,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<crate::DbState>();
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        let workspace =
            crate::im_workspace::load(&conn)?.ok_or("IM_WORKSPACE_MISSING: 请先初始化原配置")?;
        let skill = skill_packages::packages(&workspace)?
            .into_iter()
            .find(|skill| skill.id == id && skill.version == version)
            .ok_or("目录技能缺失或版本已变更，请刷新")?;
        skill_packages::read_for_center(&skill, &path)
    })
    .await
    .map_err(|_| "目录技能文件读取未完成")?
}

fn local_connector_check(connector: &Value) -> Result<&'static str, &'static str> {
    let config = &connector["config"];
    let required = |key| -> Result<String, &'static str> {
        let raw = text(config, key);
        let plain = crate::secret_protect::unprotect_secret(raw)
            .map_err(|_| "本机密钥解密失败，请重新填写")?;
        if plain.trim().is_empty() {
            Err("必填配置未填写完整")
        } else {
            Ok(plain)
        }
    };
    match text(connector, "kind") {
        "skywalking" => {
            if config
                .get("env")
                .is_some_and(|env| !matches!(env.as_str(), Some("test" | "prod")))
            {
                return Err("日志连接器环境必须选择测试或生产");
            }
            let address = required("addr")?;
            let parsed = url::Url::parse(&address).map_err(|_| "日志地址不是有效 URL")?;
            if !matches!(parsed.scheme(), "http" | "https")
                || parsed.host_str().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
            {
                return Err("日志地址需要不含凭据的 HTTP/HTTPS URL");
            }
            if !text(config, "header").is_empty() {
                crate::secret_protect::unprotect_secret(text(config, "header"))
                    .map_err(|_| "本机认证头解密失败，请重新填写")?;
            }
            if config["timezoneOffsetMinutes"]
                .as_i64()
                .is_some_and(|v| !(-720..=840).contains(&v))
            {
                return Err("日志时区偏移不在有效范围");
            }
        }
        "wecom-business" => {
            required("corpId")?;
            required("corpSecret")?;
        }
        "notification" => {
            let address = required("url")?;
            let parsed = url::Url::parse(&address).map_err(|_| "通知地址不是有效 URL")?;
            if !matches!(parsed.scheme(), "http" | "https")
                || parsed.host_str().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
            {
                return Err("通知地址需要不含用户凭据的 HTTP/HTTPS URL");
            }
        }
        _ => return Err("连接器类型无效"),
    }
    Ok("本机配置与密钥可用；未连接业务服务")
}

#[tauri::command]
pub async fn capability_check(
    app: tauri::AppHandle,
    kind: String,
    id: String,
    workspace_path: Option<String>,
) -> Result<Value, String> {
    let (current, package_context) = {
        let state = app.state::<crate::DbState>();
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        let snapshot = snapshot(&conn, workspace_path.as_deref())?;
        let current = resource(&snapshot, &kind, &id)
            .cloned()
            .ok_or("能力资源不存在，请刷新")?;
        let package_context = if kind == "skill" && current["version"].is_string() {
            skill_packages::packages(&snapshot["workspace"])?
                .into_iter()
                .find(|package| package.id == id)
                .map(|package| (package, snapshot["workspace"].clone()))
        } else {
            None
        };
        (current, package_context)
    };
    let fp = fingerprint(&current);
    let mut tools = vec![];
    let mut reverse_doc_tools = None;
    let result = match kind.as_str() {
        "connector" if matches!(text(&current, "kind"), "b1-test" | "b1-production") => {
            crate::im_b1::check_connector(&current)
                .map(|_| "本机配置与密钥可用；未连接业务服务".to_owned())
        }
        "connector" => local_connector_check(&current)
            .map(str::to_string)
            .map_err(str::to_string),
        "skill" if package_context.is_some() => {
            let (package, workspace) = package_context.expect("package context checked");
            tokio::task::spawn_blocking(move || skill_packages::check(&package, &workspace))
                .await
                .map_err(|_| "目录技能检查未完成")?
        }
        "skill" => {
            if matches!(text(&current, "source"), "project" | "global") {
                if current["path"]
                    .as_str()
                    .is_some_and(|path| Path::new(path).is_file())
                {
                    Ok("技能来源文件存在；未执行技能".into())
                } else {
                    Err("技能来源文件不存在，请重新发现".into())
                }
            } else {
                Ok("本机技能记录存在；未执行技能".into())
            }
        }
        "mcp" => {
            if text(&current, "command").trim().is_empty() {
                Err("请先填写 MCP 启动命令".into())
            } else {
                let spec = crate::mcp::McpServerSpec {
                    name: text(&current, "name").into(),
                    command: text(&current, "command").into(),
                    args: text(&current, "args").into(),
                };
                match tokio::task::spawn_blocking(move || crate::mcp::probe_tools(&spec)).await {
                    Ok(Ok((list, allowed))) => {
                        reverse_doc_tools = Some(allowed);
                        tools = list
                            .into_iter()
                            .map(|tool| json!({"name":tool.name,"description":tool.description}))
                            .collect();
                        Ok("已完成握手并列出工具；未调用工具".into())
                    }
                    // Child output can echo arguments and credentials. Never
                    // persist or return arbitrary server errors in diagnostics.
                    _ => Err(
                        "MCP 握手或工具列表检查失败，请检查启动命令与本机服务（最长 40 秒）".into(),
                    ),
                }
            }
        }
        _ => return Err("未知能力类型".into()),
    };
    let mut check = json!({"kind":kind,"id":id,"fingerprint":fp,"checkedAt":chrono::Utc::now().to_rfc3339(),"ok":result.is_ok(),"message":result.unwrap_or_else(|message|message),"tools":tools});
    if let Some(allowed) = reverse_doc_tools {
        check["reverseDocTools"] = json!(allowed);
    }
    let state = app.state::<crate::DbState>();
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    let latest = snapshot(&conn, workspace_path.as_deref())?;
    if resource(&latest, &kind, &id).is_none_or(|resource| fingerprint(resource) != fp) {
        return Err("CAPABILITY_CONFLICT: 检查期间配置已变化，请重试".into());
    }
    conn.execute("INSERT INTO capability_checks(kind,id,document) VALUES(?1,?2,?3) ON CONFLICT(kind,id) DO UPDATE SET document=excluded.document",params![kind,id,check.to_string()]).map_err(|e|e.to_string())?;
    Ok(check)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        crate::im_workspace::init(&db).unwrap();
        db.execute_batch("CREATE TABLE mcp_servers(id TEXT PRIMARY KEY,name TEXT NOT NULL,command TEXT NOT NULL,args TEXT NOT NULL,enabled INTEGER NOT NULL,created_at TEXT NOT NULL,updated_at TEXT NOT NULL);
            CREATE TABLE app_settings(key TEXT PRIMARY KEY,value TEXT NOT NULL,updated_at TEXT);
            CREATE TABLE reverse_doc_projects(id TEXT PRIMARY KEY,data TEXT NOT NULL);
            INSERT INTO mcp_servers VALUES('m','local','node','fixture.js',1,'created','old');").unwrap();
        crate::im_workspace::save(&mut db, json!({"schemaVersion":1,"revision":0,
            "accounts":[{"id":"a","name":"BOT A","channel":"weixin","profileId":"p","enabled":true,"credentials":{},"access":{}}],
            "profiles":[{"id":"p","name":"Profile P","revision":1,"config":{},"skillNames":["s"],"connectorIds":["c"],"mcpServerIds":["m"]}],
            "connectors":[{"id":"c","name":"Connector C","kind":"skywalking","config":{"addr":"https://test.invalid","header":"secret"}}],
            "skills":[{"name":"s","description":"Skill S","body":"full body","source":"custom","enabled":true,"allowedTools":[]}]})).unwrap();
        db.execute("INSERT INTO im_mcp_grants VALUES('g',?1,'hash',NULL)", [json!({"id":"g","name":"Client G","profileIds":["p"],"connectorIds":["c"],"tools":["task_start"],"allowWrite":false}).to_string()]).unwrap();
        db
    }
    fn request(kind: &str, id: &str) -> CapabilityMutation {
        CapabilityMutation {
            kind: kind.into(),
            id: id.into(),
            expected_revision: 1,
            resource: None,
            expected_updated_at: None,
            expected_fingerprint: None,
            detach: false,
            workspace_path: None,
        }
    }

    #[test]
    fn snapshot_maps_original_mcp_rows_and_real_profile_bot_grant_references() {
        let db = fixture();
        let value = snapshot(&db, None).unwrap();
        assert_eq!(value["mcpServers"][0]["enabled"], true);
        assert_eq!(value["mcpServers"][0]["updatedAt"], "old");
        let refs = value["usages"]["connector:c"].as_array().unwrap();
        for kind in ["profile", "bot", "grant"] {
            assert!(refs.iter().any(|u| u["kind"] == kind), "missing {kind}");
        }
        assert!(refs.iter().filter(|u| u["kind"] != "grant").all(|u| {
            u["route"] == "im-bots?view=profiles&profile=p&pane=resources&kind=connector"
        }));
        assert!(!refs.iter().any(|u| u["kind"] == "tianji"));
        assert!(!value["usages"]["mcp:m"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["kind"] == "grant"));
    }

    #[test]
    fn disabled_production_connector_cannot_retain_sending_permission() {
        let mut db = fixture();
        let mut update = request("connector", "production");
        update.resource = Some(json!({"id":"production", "kind":"b1-production", "enabled":false,
            "config":{"sendEnabled":true,"sendHost":"fixture"}}));
        mutate(&mut db, &update, false).unwrap();
        let saved = crate::im_workspace::load(&db).unwrap().unwrap();
        let connector = saved["connectors"].as_array().unwrap().iter()
            .find(|connector| connector["id"] == "production").unwrap();
        assert_eq!(connector["enabled"], false);
        assert_eq!(connector["config"]["sendEnabled"], false);
        assert!(connector["config"].get("sendHost").is_none());
    }

    #[test]
    fn snapshot_projects_builtin_catalog_without_creating_mcp_resources() {
        let db = fixture();
        let value = snapshot(&db, None).unwrap();
        let tools = value["reverseDocBuiltinTools"].as_array().unwrap();
        let writer = tools
            .iter()
            .find(|tool| tool["name"] == "document_write")
            .unwrap();
        assert_eq!(writer["group"], "documents");
        assert_eq!(writer["roles"], json!(["writer"]));
        assert_eq!(writer["condition"], "tracked");
        assert!(writer["description"]
            .as_str()
            .is_some_and(|text| !text.is_empty()));
        assert_eq!(value["mcpServers"].as_array().unwrap().len(), 1);
        assert!(resource(&value, "mcp", "document_write").is_none());
    }

    #[test]
    fn deletion_requires_detach_and_removes_all_connector_references_atomically() {
        let mut db = fixture();
        let mut req = request("connector", "c");
        assert!(mutate(&mut db, &req, true)
            .unwrap_err()
            .starts_with("CAPABILITY_IN_USE"));
        assert_eq!(
            crate::im_workspace::load(&db).unwrap().unwrap()["revision"],
            1
        );
        req.detach = true;
        let (result, affected) = mutate(&mut db, &req, true).unwrap();
        assert_eq!(affected, ["p"]);
        assert_eq!(result["workspace"]["revision"], 2);
        assert_eq!(result["workspace"]["connectors"], json!([]));
        assert_eq!(
            result["workspace"]["profiles"][0]["connectorIds"],
            json!([])
        );
        let raw: String = db
            .query_row("SELECT document FROM im_mcp_grants WHERE id='g'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&raw).unwrap()["connectorIds"],
            json!([])
        );
    }

    #[test]
    fn rejected_workspace_write_rolls_back_resource_and_detach_changes() {
        let mut db = fixture();
        db.execute_batch("CREATE TRIGGER reject_write BEFORE UPDATE ON im_workspace BEGIN SELECT RAISE(ABORT,'fixture rejection');END;").unwrap();
        let mut req = request("connector", "c");
        req.detach = true;
        assert!(mutate(&mut db, &req, true).is_err());
        assert_eq!(
            crate::im_workspace::load(&db).unwrap().unwrap()["connectors"][0]["id"],
            "c"
        );
        let raw: String = db
            .query_row("SELECT document FROM im_mcp_grants WHERE id='g'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&raw).unwrap()["connectorIds"],
            json!(["c"])
        );
    }

    #[test]
    fn stale_mcp_timestamp_cannot_overwrite_original_row() {
        let mut db = fixture();
        let mut req = request("mcp", "m");
        req.expected_updated_at = Some("stale".into());
        req.resource = Some(
            json!({"id":"m","name":"changed","command":"node","args":"x","enabled":false,"createdAt":"spoofed","updatedAt":"stale"}),
        );
        assert!(mutate(&mut db, &req, false)
            .unwrap_err()
            .starts_with("CAPABILITY_CONFLICT"));
        assert_eq!(
            snapshot(&db, None).unwrap()["mcpServers"][0]["name"],
            "local"
        );
        req.expected_updated_at = Some("old".into());
        let (result, affected) = mutate(&mut db, &req, false).unwrap();
        assert_eq!(affected, ["p"]);
        assert_eq!(result["mcpServers"][0]["createdAt"], "created");
        assert_eq!(result["mcpServers"][0]["name"], "changed");
        assert_eq!(result["workspace"]["profiles"][0]["revision"], 2);
        assert!(mutate(&mut db, &req, false)
            .unwrap_err()
            .starts_with("IM_WORKSPACE_CONFLICT"));
    }

    #[test]
    fn connector_secret_omission_keeps_ciphertext_and_empty_string_clears() {
        let mut db = fixture();
        let before = crate::im_workspace::load(&db).unwrap().unwrap()["connectors"][0]["config"]
            ["header"]
            .clone();
        let mut req = request("connector", "c");
        req.resource = Some(
            json!({"id":"c","name":"Edited","kind":"skywalking","config":{"addr":"https://other.invalid"}}),
        );
        let (result, _) = mutate(&mut db, &req, false).unwrap();
        assert_eq!(
            result["workspace"]["connectors"][0]["config"]["header"],
            before
        );
        req.expected_revision = 2;
        req.resource.as_mut().unwrap()["config"]["header"] = json!("");
        let (result, _) = mutate(&mut db, &req, false).unwrap();
        assert_eq!(result["workspace"]["connectors"][0]["config"]["header"], "");
    }

    #[test]
    fn stale_file_skill_save_cannot_touch_the_original_source() {
        let mut db = fixture();
        let root = std::env::temp_dir().join(format!("aw-cap-skill-{:x}", rand::random::<u128>()));
        let directory = root.join(".ai-workbench/skills/example");
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("SKILL.md");
        let original = "---\nname: example\nmode: doc\n---\noriginal full body";
        std::fs::write(&path, original).unwrap();
        let skill = crate::im_services::list_skills(None, root.to_str())
            .into_iter()
            .find(|s| s.name == "example")
            .unwrap();
        let mut req = request("skill", "example");
        req.workspace_path = root.to_str().map(str::to_string);
        req.expected_revision = 0;
        let mut raw = serde_json::to_value(skill).unwrap();
        req.expected_fingerprint = Some(fingerprint(&raw));
        raw["body"] = json!("edited full body");
        req.resource = Some(raw);
        assert!(mutate(&mut db, &req, false)
            .unwrap_err()
            .starts_with("IM_WORKSPACE_CONFLICT"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        req.expected_revision = 1;
        let (result, _) = mutate(&mut db, &req, false).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("mode: doc") && saved.ends_with("edited full body"));
        assert!(result["skills"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "example" && s["body"] == "edited full body"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn externally_edited_file_skill_fingerprint_rejects_stale_draft() {
        let mut db = fixture();
        let root =
            std::env::temp_dir().join(format!("aw-cap-external-{:x}", rand::random::<u128>()));
        let dir = root.join(".ai-workbench/skills/example");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("SKILL.md");
        std::fs::write(&path, "---\nname: example\n---\noriginal").unwrap();
        let old = snapshot(&db, root.to_str()).unwrap();
        let skill = resource(&old, "skill", "example").unwrap();
        let mut req = request("skill", "example");
        req.workspace_path = root.to_str().map(str::to_string);
        req.resource = Some(skill.clone());
        req.expected_fingerprint = Some(fingerprint(skill));
        req.resource.as_mut().unwrap()["body"] = json!("draft edit");
        std::fs::write(&path, "---\nname: example\n---\nexternal edit").unwrap();
        assert!(mutate(&mut db, &req, false)
            .unwrap_err()
            .starts_with("CAPABILITY_CONFLICT"));
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .ends_with("external edit"));
        assert_eq!(
            crate::im_workspace::load(&db).unwrap().unwrap()["revision"],
            1
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn verification_is_bound_to_current_config_and_local_checks_never_echo_secrets() {
        let mut db = fixture();
        let first = snapshot(&db, None).unwrap();
        let server = &first["mcpServers"][0];
        db.execute("INSERT INTO capability_checks VALUES('mcp','m',?1)",[json!({"kind":"mcp","id":"m","fingerprint":fingerprint(server),"checkedAt":"fixture","ok":true,"message":"fixture","tools":[]}).to_string()]).unwrap();
        assert_eq!(
            snapshot(&db, None).unwrap()["checks"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        db.execute(
            "UPDATE mcp_servers SET args='changed externally' WHERE id='m'",
            [],
        )
        .unwrap();
        assert_eq!(snapshot(&db, None).unwrap()["checks"], json!([]));
        let connector =
            json!({"kind":"notification","config":{"url":"enc:v1:broken-secret-never-echo"}});
        let error = local_connector_check(&connector).unwrap_err();
        assert!(!error.contains("broken-secret"));
        assert!(local_connector_check(
            &json!({"kind":"skywalking","config":{"addr":"https://local.invalid/graphql"}})
        )
        .is_ok());
    }
}
