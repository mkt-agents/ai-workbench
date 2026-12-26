//! Resolve explicit capability-profile resources for IM and external MCP tasks.
use rusqlite::Connection;
use serde_json::{json, Value};
use tauri::Manager;

fn read_rows(conn: &Connection, table: &str) -> Result<Vec<Value>, String> {
    let mut statement = conn
        .prepare(&format!("SELECT * FROM {table}"))
        .map_err(|e| e.to_string())?;
    let names: Vec<String> = statement
        .column_names()
        .iter()
        .map(|name| name.to_string())
        .collect();
    let mut rows = statement.query([]).map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let mut object = serde_json::Map::new();
        for (index, name) in names.iter().enumerate() {
            use rusqlite::types::ValueRef;
            let value = match row.get_ref(index).map_err(|e| e.to_string())? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(n) => json!(n),
                ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
                ValueRef::Blob(_) => Value::Null,
            };
            object.insert(name.clone(), value);
        }
        result.push(Value::Object(object));
    }
    Ok(result)
}

fn text<'a>(object: &'a Value, key: &str) -> &'a str {
    object[key].as_str().unwrap_or("")
}
fn get<'a>(object: &'a Value, key: &str, default: &'a Value) -> &'a Value {
    object.get(key).filter(|v| !v.is_null()).unwrap_or(default)
}

fn model_json(row: &Value) -> Result<Value, String> {
    let api_key = crate::secret_protect::unprotect_secret(text(row, "api_key"))?;
    Ok(
        json!({"id":row["id"],"name":row["name"],"provider":row["provider"],"apiKey":api_key,
        "authType":row["auth_type"],"baseUrl":row["base_url"],"model":row["model"],
        "temperature":row["temperature"].as_f64().unwrap_or(0.7),"maxTokens":row["max_tokens"].as_i64().unwrap_or(4096),
        "contextWindowTokens":row["context_window_tokens"],"outputBudgetMode":row["output_budget_mode"],
        "capabilityCache":row["capability_cache"].as_str().and_then(|raw| serde_json::from_str::<Value>(raw).ok()),
        "isDefault":row["is_default"].as_i64() == Some(1),"vision":row["vision"].as_i64() == Some(1),"visionMode":row["vision_mode"]}),
    )
}

pub(crate) fn build_profile_request(
    app: &tauri::AppHandle,
    workspace: &Value,
    profile_id: &str,
) -> Result<crate::wecom_channel::WecomApplyRequest, String> {
    let state = app.state::<crate::DbState>();
    let (models, servers, settings) = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        let mut settings = serde_json::Map::new();
        for row in read_rows(&conn, "app_settings")? {
            if let (Some(key), Some(raw)) = (row["key"].as_str(), row["value"].as_str()) {
                if let Ok(value) = serde_json::from_str::<Value>(raw) {
                    settings.insert(key.into(), value);
                }
            }
        }
        (
            read_rows(&conn, "ai_models")?,
            read_rows(&conn, "mcp_servers")?,
            Value::Object(settings),
        )
    };
    profile_request(workspace, profile_id, &models, &servers, &settings)
}

fn profile_request(
    workspace: &Value,
    profile_id: &str,
    models: &[Value],
    servers: &[Value],
    settings: &Value,
) -> Result<crate::wecom_channel::WecomApplyRequest, String> {
    let profile = workspace["profiles"]
        .as_array()
        .and_then(|profiles| profiles.iter().find(|p| p["id"] == profile_id))
        .ok_or("能力方案不存在")?;
    let config = &profile["config"];
    let engine = match text(config, "engine") {
        "dsh" => "dsh",
        "codex" => "codex",
        _ => "tianji",
    };
    let pinned = text(config, "tianjiModel");
    let scene = settings["aiSceneModels"]["aiHub"].as_str().unwrap_or("");
    let selected = models
        .iter()
        .find(|m| !pinned.is_empty() && text(m, "id") == pinned)
        .or_else(|| {
            models
                .iter()
                .find(|m| !scene.is_empty() && text(m, "id") == scene)
        })
        .or_else(|| models.iter().find(|m| m["is_default"].as_i64() == Some(1)))
        .or(models.first());
    if engine == "tianji" && selected.is_none() {
        return Err("未配置可用的天玑模型，请在模型广场添加模型".into());
    }
    // Migration snapshots the old fallback once. A reusable profile must never
    // acquire the desktop's currently selected repository as ambient authority.
    let repo = text(config, "repoPath");
    let permission = match text(config, "permission") {
        "workspace" => "workspace",
        "review" => "review",
        "full" => "full",
        _ => "read",
    };
    let allowed = profile["mcpServerIds"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    // Desktop Tianji's switch belongs to desktop sessions. BOT profiles own
    // their explicit bindings; only resource availability filters those IDs.
    let mcp: Vec<Value> = servers.iter().filter(|server| server["enabled"].as_i64() != Some(0) && allowed.iter().any(|id| id == &server["id"]) && !crate::im_services::is_self_bridge(text(server,"command"),text(server,"args")))
        .map(|server| json!({"name":server["name"],"command":server["command"],"args":server["args"]})).collect();
    let skill_block = crate::im_services::enabled_skill_block(workspace, profile, repo);
    let agent = selected.filter(|_| engine != "codex" && (engine == "tianji" || text(config,"docgenEngine") == "tianji")).map(|model| -> Result<Value,String> {
        let protocol = |row:&Value| if text(row,"provider")=="anthropic" {"anthropic"} else {"openai"};
        let fallback=models.iter().find(|other| other["id"]!=model["id"] && protocol(other)==protocol(model)
            && !text(other,"model").is_empty() && !text(other,"base_url").is_empty()
            && (text(other,"model")!=text(model,"model") || text(other,"base_url").trim_end_matches('/')!=text(model,"base_url").trim_end_matches('/')))
            .map(model_json).transpose()?;
        Ok(json!({"config":model_json(model)?,"fallbackConfig":fallback,"repoPath":repo,"permission":permission,"tools":true,
            "thinking":text(config,"tianjiThinking"),"vision":model["vision"].as_i64() == Some(1),
            "diffConfirm":settings["agentDiffConfirm"] == true,"alwaysAllow":get(settings,"agentAlwaysAllow",&json!([])),
            "webAllow":get(settings,"agentWebAllow",&json!([])),"webTier":get(settings,"agentWebTier",&json!("allowlist")),
            "webSearchProvider":text(settings,"agentWebSearchProvider"),"webSearchKey":crate::secret_protect::unprotect_secret(text(settings,"agentWebSearchKey"))?,
            "subagents":settings["agentSubagents"] == true,"parallelReads":settings["agentParallelReads"] != false,
            "retries":settings["agentRetries"] != false,"grepIgnore":settings["agentGrepIgnore"] != false,"planFirst":settings["agentPlanFirst"] == true,
            "contextTokens":settings["agentContextTokens"].as_u64().unwrap_or(0),"resultCap":settings["agentResultCap"].as_u64().unwrap_or(0),
            "anthropicStream":settings["agentAnthropicStream"] != false,"mcpEnabled":true,"mcp":mcp,"systemExtra":""}))
    }).transpose()?;
    let mut request = json!({"enabled":true,"botId":"","botSecret":"","botDisplayName":profile["name"],"engine":engine,
        "permission":permission,"workspace":repo,"dshModel":text(config,"dshModel"),"dshEffort":text(config,"dshEffort"),
        "codexModel":text(config,"codexModel"),"codexEffort":text(config,"codexEffort"),"codexProfileId":profile_id,"codexProfileRevision":profile["revision"].as_u64().unwrap_or(0),
        "answerMode":get(config,"answerMode",&json!("auto")),"docDir":get(config,"docDir",&json!("doc")),
        "selfIntro":text(config,"selfIntro"),"enhanceDmEnabled":config["enhanceDmEnabled"] == true,"enhanceGroupEnabled":config["enhanceGroupEnabled"] == true,
        "enhanceDm":text(config,"enhanceDm"),"enhanceGroup":text(config,"enhanceGroup"),"maxJobs":config["maxJobs"].as_u64().unwrap_or(2),
        "skillBlock":skill_block,"dmPolicy":"open","groupPolicy":"disabled","mcpEnabled":true,"mcp":mcp,"agent":agent});
    request["webAllow"] = get(settings, "agentWebAllow", &json!([])).clone();
    if engine == "codex" {
        request["codexPlanFirst"] = json!(settings["agentPlanFirst"] == true);
        request["codexSubagents"] = json!(settings["agentSubagents"] == true);
        let mut warnings = Vec::new();
        let skills = crate::im_services::list_skills(Some(workspace), Some(repo));
        for name in profile["skillNames"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            match skills.iter().find(|skill| skill.name == name) {
                None => warnings.push(format!("技能 {name} 已缺失")),
                Some(skill) if !skill.enabled => warnings.push(format!("技能 {name} 已停用")),
                _ => {}
            }
        }
        for id in allowed.iter().filter_map(Value::as_str) {
            match servers.iter().find(|server| server["id"] == id) {
                None => warnings.push(format!("MCP {id} 已缺失")),
                Some(server) if server["enabled"].as_i64() == Some(0) => warnings.push(format!("MCP {} 已停用", text(server, "name"))),
                Some(server) if crate::im_services::is_self_bridge(text(server,"command"),text(server,"args")) => warnings.push(format!("MCP {} 是本机 IM 桥，禁止递归调用", text(server,"name"))),
                _ => {}
            }
        }
        for id in profile["connectorIds"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !workspace["connectors"].as_array().into_iter().flatten().any(|c| c["id"] == id) {
                warnings.push(format!("连接器 {id} 已缺失"));
            }
        }
        request["codexResourceWarnings"] = json!(warnings);
    }
    request["webTier"] = get(settings, "agentWebTier", &json!("off")).clone();
    request["webSearchProvider"] = text(settings, "agentWebSearchProvider").into();
    request["webSearchKey"] = json!(crate::secret_protect::unprotect_secret(
        text(settings, "agentWebSearchKey")
    )?);
    // These fields still serve legacy automation consumers. Preserve them until
    // their separate reverse-document project migration owns the configuration.
    for field in [
        "autoUpdateEnabled",
        "autoUpdateTime",
        "releaseBranch",
        "docgenCron",
        "docgenEngine",
        "docgenDshModel",
        "docgenDshEffort",
        "docgenRepoPath",
        "docgenDocDir",
        "docgenLookbackDays",
        "docgenSyncSources",
        "docgenRepoAllowlist",
        "docgenSystemPrompt",
        "docgenQualityPrompt",
        "docgenPreview",
        "docgenFullInit",
        "docgenQualityCheck",
        "docgenQualityGate",
        "docgenPollRelease",
        "autoCommit",
        "autoPush",
    ] {
        if let Some(value) = config.get(field).filter(|v| !v.is_null()) {
            request[field] = value.clone();
        }
    }
    if let Some(agent) = request.get("agent").filter(|a| a.is_object()).cloned() {
        let mut doc_agent = agent;
        let pinned = text(config, "docgenTianjiModel");
        if let Some(model) = models
            .iter()
            .find(|m| !pinned.is_empty() && text(m, "id") == pinned)
        {
            doc_agent["config"] = model_json(model)?;
        }
        doc_agent["thinking"] = json!(text(config, "docgenTianjiThinking"));
        let doc_repo = text(config, "docgenRepoPath");
        if !doc_repo.is_empty() {
            doc_agent["repoPath"] = json!(doc_repo);
        }
        request["docgenAgent"] = doc_agent;
    }
    // An explicitly bound managed log package reserves the route even while
    // disabled or pending version review. Only the bridge grants actual use.
    // Legacy profiles may use a single source, including one tagged by migration.
    let log_sources = crate::im_connector_route::bound(workspace, profile, "skywalking");
    if let [connector] = log_sources.as_slice() {
        let managed_logs = crate::skill_packages::packages(workspace)?.iter().any(|skill| {
            skill.name == crate::im_skill_runtime::LOG_SKILL
                && profile["skillPackageBindings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|binding| binding["skillId"] == skill.id)
        });
        if crate::im_connector_route::enabled(connector)
            && (connector["config"]["env"].is_null()
                || matches!(connector["config"]["env"].as_str(), Some("" | "test" | "prod")))
            && !managed_logs
        {
            let source = &connector["config"];
            request["skywalkingAddr"] = json!(text(source, "addr"));
            request["skywalkingHeader"] = json!(crate::secret_protect::unprotect_secret(
                text(source, "header")
            )?);
            request["skywalkingTimezoneOffsetMinutes"] = source["timezoneOffsetMinutes"].clone();
        }
    }
    let bound = profile["connectorIds"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for connector in workspace["connectors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| crate::im_connector_route::enabled(c) && bound.iter().any(|id| id == &c["id"]))
    {
        let source = &connector["config"];
        match text(connector, "kind") {
            "wecom-business" => {
                request["corpId"] = source["corpId"].clone();
                request["corpSecret"] = source["corpSecret"].clone();
            }
            "notification" => {
                let field = match text(source, "service") {
                    "feishu" => "webhookFeishu",
                    "dingtalk" => "webhookDingtalk",
                    _ => "webhookUrl",
                };
                request[field] = source["url"].clone();
            }
            _ => {}
        }
    }
    serde_json::from_value(request).map_err(|e| format!("能力方案配置无效：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn workspace() -> Value {
        json!({"profiles":[{"id":"p","name":"test","config":{"engine":"dsh","permission":"mystery","repoPath":"D:/work"},"mcpServerIds":["a","b"],"connectorIds":[],"skillNames":[]}],"connectors":[{"id":"other","kind":"skywalking","config":{"addr":"https://other"}}],"skills":[]})
    }
    #[test]
    fn missing_resource_does_not_inherit_other_bots_and_unknown_permission_is_read() {
        let req = profile_request(&workspace(), "p", &[], &[], &json!({})).unwrap();
        assert!(req.skywalking_addr.is_empty());
        assert!(req.corp_id.is_empty());
        assert_eq!(req.permission, "read");
        assert_eq!(req.engine, "dsh");
    }

    #[test]
    fn legacy_skywalking_stays_single_and_cannot_bypass_managed_log_routing() {
        let mut data = workspace();
        data["connectors"] = json!([
            {"id":"legacy","kind":"skywalking","config":{"addr":"http://127.0.0.1:1","header":"Authorization: fixture"}},
            {"id":"test-a","kind":"skywalking","config":{"env":"test","addr":"http://127.0.0.1:2"}},
            {"id":"test-b","kind":"skywalking","config":{"env":"test","addr":"http://127.0.0.1:3"}}
        ]);
        let load = |data: &Value| profile_request(data, "p", &[], &[], &json!({})).unwrap();
        data["profiles"][0]["connectorIds"] = json!(["legacy"]);
        assert_eq!(load(&data).skywalking_addr, "http://127.0.0.1:1");
        data["connectors"][0]["enabled"] = json!(false);
        assert!(load(&data).skywalking_addr.is_empty());
        data["connectors"][0]["enabled"] = json!(true);
        data["profiles"][0]["connectorIds"] = json!(["test-a"]);
        assert_eq!(load(&data).skywalking_addr, "http://127.0.0.1:2");
        data["profiles"][0]["connectorIds"] = json!(["legacy", "test-a"]);
        assert!(load(&data).skywalking_addr.is_empty());
        data["profiles"][0]["connectorIds"] = json!(["test-a", "test-b"]);
        data["connectors"][2]["enabled"] = json!(false);
        assert!(load(&data).skywalking_addr.is_empty());

        let id = format!("package-{}", "a".repeat(32));
        let version = "b".repeat(32);
        data["skillPackages"] = json!([{
            "id": id, "name": crate::im_skill_runtime::LOG_SKILL, "description": "Fixture",
            "version": version, "enabled": true, "files": {"SKILL.md": "c".repeat(64)},
            "dependencies": [], "entries": [], "bundle": "d".repeat(32)
        }]);
        data["profiles"][0]["skillPackageBindings"] = json!([{
            "skillId": id, "version": version, "entryIds": []
        }]);
        data["profiles"][0]["connectorIds"] = json!(["legacy"]);
        let req = load(&data);
        assert!(req.skywalking_addr.is_empty() && req.skywalking_header.is_empty());
        data["profiles"][0]["connectorIds"] = json!(["test-a"]);
        assert!(load(&data).skywalking_addr.is_empty());
        data["skillPackages"][0]["enabled"] = json!(false);
        assert!(load(&data).skywalking_addr.is_empty());
        data["skillPackages"][0]["enabled"] = json!(true);
        data["skillPackages"][0]["version"] = json!("e".repeat(32));
        assert!(load(&data).skywalking_addr.is_empty());
        data["profiles"][0]["skillPackageBindings"] = json!([]);
        assert_eq!(load(&data).skywalking_addr, "http://127.0.0.1:2");
    }
    #[test]
    fn codex_profile_preserves_permission_and_resources() {
        let mut data = workspace();
        data["profiles"][0]["revision"] = json!(3);
        data["profiles"][0]["config"] = json!({"engine":"codex","repoPath":"D:/work","docDir":"D:/docs","permission":"full","codexModel":"gpt-fixture","codexEffort":"high","tianjiModel":"other","dshModel":"other-dsh","docgenEngine":"tianji"});
        let servers = vec![
            json!({"id":"a","name":"bound","enabled":1,"command":"node","args":"fixture.cjs"}),
        ];
        let req = profile_request(&data, "p", &[], &servers, &json!({})).unwrap();
        assert_eq!(req.engine, "codex");
        assert_eq!(req.permission, "full");
        assert_eq!(req.workspace, "D:/work");
        assert_eq!(req.doc_dir, "D:/docs");
        assert_eq!(req.codex_model, "gpt-fixture");
        assert_eq!(req.codex_effort, "high");
        assert_eq!(req.codex_profile_revision, 3);
        assert!(req.agent.is_none() && req.docgen_agent.is_none());
        assert_eq!(req.mcp.unwrap().len(), 1);
    }
    #[test]
    fn limits_mcp_to_selected_services_and_blocks_self_bridge() {
        let servers = vec![
            json!({"id":"a","name":"safe","enabled":1,"command":"node","args":"safe.js"}),
            json!({"id":"b","name":"self","enabled":1,"command":"app.exe","args":"--im-mcp"}),
            json!({"id":"c","name":"other","enabled":1,"command":"node","args":"other.js"}),
        ];
        let req = profile_request(&workspace(), "p", &[], &servers, &json!({})).unwrap();
        assert_eq!(
            req.mcp
                .unwrap()
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["safe"]
        );
    }
    #[test]
    fn desktop_mcp_switch_does_not_disable_explicit_bot_profile_resources() {
        let mut data = workspace();
        data["profiles"][0]["config"]["engine"] = json!("tianji");
        let models = vec![
            json!({"id":"one","name":"one","provider":"openai","api_key":"","base_url":"https://fixture.invalid","model":"one","is_default":1}),
        ];
        let servers = vec![
            json!({"id":"a","name":"bound","enabled":1,"command":"node","args":"fixture.cjs"}),
            json!({"id":"b","name":"disabled","enabled":0,"command":"node","args":"disabled.cjs"}),
            json!({"id":"unbound","name":"unbound","enabled":1,"command":"node","args":"unbound.cjs"}),
        ];
        let req = profile_request(
            &data,
            "p",
            &models,
            &servers,
            &json!({"agentMcpEnabled":false}),
        )
        .unwrap();
        assert_eq!(req.mcp_enabled, Some(true));
        assert_eq!(
            req.mcp
                .unwrap()
                .iter()
                .map(|server| server.name.as_str())
                .collect::<Vec<_>>(),
            ["bound"]
        );
        let agent = req.agent.unwrap();
        assert!(agent.mcp_enabled);
        assert_eq!(
            agent
                .mcp
                .iter()
                .map(|server| server.name.as_str())
                .collect::<Vec<_>>(),
            ["bound"]
        );
    }
    #[test]
    fn empty_profile_workspace_never_uses_ambient_desktop_selection() {
        let mut data = workspace();
        data["profiles"][0]["config"]["repoPath"] = json!("");
        let req = profile_request(
            &data,
            "p",
            &[],
            &[],
            &json!({"currentGitRepo":"D:/unrelated"}),
        )
        .unwrap();
        assert!(req.workspace.is_empty());
    }
    #[test]
    fn preserves_docgen_fields_and_tianji_fallback_model() {
        let mut data = workspace();
        data["profiles"][0]["config"] = json!({"engine":"tianji","repoPath":"D:/work","autoUpdateEnabled":true,"docgenCron":"0 23 * * *","docgenPreview":true,"docgenLookbackDays":14,"docgenQualityGate":true,"autoPush":false});
        let models = vec![
            json!({"id":"one","name":"one","provider":"openai","api_key":"","base_url":"https://one.test","model":"one","is_default":1}),
            json!({"id":"two","name":"two","provider":"openai","api_key":"","base_url":"https://two.test","model":"two"}),
        ];
        let req = profile_request(&data, "p", &models, &[], &json!({})).unwrap();
        assert!(req.auto_update_enabled);
        assert_eq!(req.docgen_cron, "0 23 * * *");
        assert!(req.docgen_preview);
        assert_eq!(req.docgen_lookback_days, 14);
        assert_eq!(req.agent.unwrap().fallback_config.unwrap().model, "two");
    }
}
