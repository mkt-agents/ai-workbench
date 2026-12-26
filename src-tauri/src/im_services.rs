//! Shared skill catalog and capability task commands for desktop and MCP.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use tauri::Manager;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImSkill {
    pub name: String,
    pub description: String,
    pub body: String,
    pub source: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
}
fn yes() -> bool {
    true
}

pub(crate) fn builtins() -> Vec<ImSkill> {
    [
        ("document-research", "文档检索与溯源", "先检索已绑定工作区的文档；引用准确路径与章节。资料不足时说明缺口，不编造业务结论。必要时再查关联源码。", vec!["read_file", "grep", "symbols"]),
        ("code-analysis", "代码定位与调用链分析", "从入口沿调用链读取实现、校验与错误分支。只报告源码证明的行为，并附上文件与符号；未经用户授权不修改文件。", vec!["read_file", "grep", "symbols", "lsp", "git_read"]),
        ("linked-analysis", "文档、代码与日志联动分析", "先明确问题和检索范围，按已绑定资源关联文档、源码与日志证据。记录每条结论的来源，显式区分已证实、推断和待验证；没有连接器时说明无法查询日志。", vec!["read_file", "grep", "symbols", "skywalking_query"]),
        ("reverse-doc", "逆向工程与文档维护", "先读源码与已有文档，核实入口、调用链、校验和错误分支，再更新受影响章节。沿用已有结构和文档风格，按业务主题组织内容，保留可追溯的源码引用。只记录有证据的功能，写入和交付遵守本次任务的权限。", vec!["read_file", "grep", "symbols", "git_read", "write_file", "edit_file"]),
        ("wecom-business", "企业微信业务文档、日程与表格", "只使用本方案显式绑定的企业微信业务连接器。先查询、核对对象，再执行用户明确请求的写操作；不得把机器人凭据当作企业应用凭据，也不回落其它 BOT。", vec!["wecom_doc_list", "wecom_doc_read", "wecom_calendar_list", "wecom_sheet_list", "wecom_doc_create", "wecom_calendar_create", "wecom_sheet_create", "wecom_sheet_add_row"]),
        ("log-investigation", "日志与调用链排障", "仅使用本方案显式绑定的日志连接器。先确认时间窗和服务，再关联日志与 trace。区分证据、推断和待验证项，避免宣称未查询的数据。", vec!["skywalking_query", "read_file", "grep"]),
    ].into_iter().map(|(name, description, body, tools)| ImSkill {
        name: name.into(), description: description.into(), body: body.into(), source: "builtin".into(),
        enabled: true, path: None, allowed_tools: tools.into_iter().map(str::to_string).collect(),
    }).collect()
}

pub(crate) fn list_skills(workspace: Option<&Value>, workspace_path: Option<&str>) -> Vec<ImSkill> {
    let mut catalog = std::collections::BTreeMap::new();
    for skill in builtins() {
        catalog.insert(skill.name.clone(), skill);
    }
    if let Some(skills) = workspace.and_then(|w| w["skills"].as_array()) {
        for raw in skills {
            if let Ok(skill) = serde_json::from_value::<ImSkill>(raw.clone()) {
                // Builtin bodies cannot be replaced by an imported workspace document.
                if skill.source == "custom" && !catalog.contains_key(&skill.name) {
                    catalog.insert(skill.name.clone(), skill);
                }
            }
        }
    }
    for entry in crate::harness_config::load(
        workspace_path
            .filter(|s| !s.trim().is_empty())
            .map(Path::new),
    )
    .skills
    {
        // Editing gets the full source body; runtime injection keeps its own cap.
        let body = std::fs::read_to_string(&entry.path)
            .ok()
            .map(|raw| split_skill_source(&raw).1)
            .unwrap_or(entry.body);
        catalog.insert(
            entry.name.clone(),
            ImSkill {
                name: entry.name,
                description: entry.description,
                body,
                source: entry.scope,
                enabled: true,
                path: Some(entry.path),
                allowed_tools: entry.allowed_tools,
            },
        );
    }
    // Source content comes from the strongest layer; enabled remains a workspace
    // preference even for builtin/project/global skills.
    if let Some(skills) = workspace.and_then(|w| w["skills"].as_array()) {
        for raw in skills {
            if let (Some(name), Some(enabled)) = (raw["name"].as_str(), raw["enabled"].as_bool()) {
                if let Some(skill) = catalog.get_mut(name) {
                    skill.enabled = enabled;
                }
            }
        }
    }
    catalog.into_values().collect()
}

/// Shared prompt block for both engines. Disabled skills cannot be injected even
/// if an old profile still lists their names; source annotations stay visible.
pub(crate) fn enabled_skill_block(workspace: &Value, profile: &Value, repo: &str) -> String {
    let names = profile["skillNames"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut sections = Vec::new();
    let mut used = 0;
    for skill in list_skills(Some(workspace), Some(repo)) {
        if !skill.enabled || !names.iter().any(|n| n.as_str() == Some(&skill.name)) {
            continue;
        }
        let body: String = skill.body.chars().take(8000).collect();
        let piece = format!("### 技能 {} · {}\n{}", skill.name, skill.source, body);
        let chars = piece.chars().count() + if sections.is_empty() { 0 } else { 2 };
        if used + chars > 24_000 {
            break;
        }
        used += chars;
        sections.push(piece);
    }
    if sections.is_empty() {
        String::new()
    } else {
        format!("\n\n【本能力方案启用的技能】\n{}", sections.join("\n\n"))
    }
}

/// The desktop indexes the same skill catalog while preserving project hooks,
/// context and file-specific metadata. Disabled center preferences apply here too.
pub(crate) fn apply_catalog_skills(
    workspace: Option<&Value>,
    root: Option<&Path>,
    config: &mut crate::harness_config::HarnessConfig,
) {
    let existing = std::mem::take(&mut config.skills);
    config.skills = list_skills(workspace, root.and_then(Path::to_str))
        .into_iter()
        .filter(|skill| skill.enabled)
        .map(|skill| {
            let original = existing.iter().find(|entry| {
                entry.name == skill.name && Some(entry.path.as_str()) == skill.path.as_deref()
            });
            crate::harness_config::SkillEntry {
                name: skill.name,
                description: skill.description,
                when_to_use: original.map(|s| s.when_to_use.clone()).unwrap_or_default(),
                allowed_tools: skill.allowed_tools,
                mode: original.map(|s| s.mode.clone()).unwrap_or_default(),
                path: skill.path.unwrap_or_default(),
                scope: skill.source,
                body: skill
                    .body
                    .chars()
                    .take(crate::harness_config::SKILL_CAP)
                    .collect(),
            }
        })
        .collect();
}

pub(crate) fn apply_shared_skills(
    app: &tauri::AppHandle,
    root: Option<&Path>,
    config: &mut crate::harness_config::HarnessConfig,
) -> Result<(), String> {
    let state = app.state::<crate::DbState>();
    let conn = state
        .conn
        .lock()
        .map_err(|_| "技能配置数据库锁不可用".to_string())?;
    let workspace = crate::im_workspace::load(&conn)?;
    apply_catalog_skills(workspace.as_ref(), root, config);
    Ok(())
}

#[tauri::command]
pub fn im_skills_list(
    state: tauri::State<'_, crate::DbState>,
    workspace_path: Option<String>,
) -> Result<Vec<ImSkill>, String> {
    if let Some(path) = workspace_path.as_deref().filter(|s| !s.is_empty()) {
        if !Path::new(path).is_dir() {
            return Err("技能工作区不存在".into());
        }
    }
    let workspace = crate::im_workspace::load(&*state.conn.lock().map_err(|e| e.to_string())?)?;
    Ok(list_skills(workspace.as_ref(), workspace_path.as_deref()))
}

#[tauri::command]
pub fn im_skill_save(
    skill: ImSkill,
    state: tauri::State<'_, crate::DbState>,
) -> Result<ImSkill, String> {
    if matches!(skill.source.as_str(), "project" | "global") {
        let workspace = crate::im_workspace::load(&*state.conn.lock().map_err(|e| e.to_string())?)?
            .ok_or("请先初始化 IM 配置")?;
        return save_file_skill(skill, &workspace);
    }
    if skill.source != "custom" {
        return Err("内置技能请复制为自定义技能后修改".into());
    }
    if !crate::im_workspace::skill_name_valid(&skill.name)
        || builtins().iter().any(|s| s.name == skill.name)
    {
        return Err("技能名称无效或与内置技能重名".into());
    }
    let mut conn = state.conn.lock().map_err(|e| e.to_string())?;
    let mut workspace = crate::im_workspace::load(&conn)?.ok_or("请先初始化 IM 配置")?;
    let skills = workspace["skills"].as_array_mut().ok_or("技能配置损坏")?;
    let mut skill = skill;
    skill.path = None;
    let raw = serde_json::to_value(&skill).map_err(|e| e.to_string())?;
    if let Some(old) = skills.iter_mut().find(|s| s["name"] == skill.name) {
        *old = raw;
    } else {
        skills.push(raw);
    }
    crate::im_workspace::save(&mut conn, workspace)?;
    Ok(skill)
}

fn split_skill_source(raw: &str) -> (Option<String>, String) {
    let text = raw.trim_start_matches('\u{feff}');
    let Some(rest) = text.strip_prefix("---") else {
        return (None, text.into());
    };
    let Some(end) = rest.find("\n---") else {
        return (None, text.into());
    };
    (
        Some(rest[..end].trim().into()),
        rest[end + 4..].trim_start_matches(['\r', '\n']).into(),
    )
}

fn save_file_skill(skill: ImSkill, workspace: &Value) -> Result<ImSkill, String> {
    save_file_skill_in_scope(skill, workspace, None)
}

pub(crate) fn save_file_skill_in_scope(
    mut skill: ImSkill,
    workspace: &Value,
    workspace_path: Option<&str>,
) -> Result<ImSkill, String> {
    if !crate::im_workspace::skill_name_valid(&skill.name) || skill.body.len() > 128_000 {
        return Err("技能名称无效或正文超过 128KB".into());
    }
    let path = skill
        .path
        .as_deref()
        .ok_or("技能缺少原始路径，请重新发现技能")?;
    let target = std::fs::canonicalize(path).map_err(|_| "技能原文件不存在")?;
    let roots: Vec<Option<&str>> = std::iter::once(None)
        .chain(workspace_path.filter(|s| !s.is_empty()).map(Some))
        .chain(
            workspace["profiles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p["config"]["repoPath"].as_str())
                .filter(|s| !s.is_empty())
                .map(Some),
        )
        .collect();
    let mut verified = None;
    for root in roots {
        let config = crate::harness_config::load(root.map(Path::new));
        if let Some(entry) = config.skills.into_iter().find(|entry| {
            entry.name == skill.name
                && entry.scope == skill.source
                && std::fs::canonicalize(&entry.path).ok().as_ref() == Some(&target)
        }) {
            verified = Some(entry);
            break;
        }
    }
    let entry = verified.ok_or("技能路径不在能力方案的项目/全局技能目录中；请重新发现技能")?;
    let layer = if skill.source == "global" {
        crate::harness_config::global_dir()
    } else {
        let root = workspace_path
            .into_iter()
            .chain(
                workspace["profiles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["config"]["repoPath"].as_str()),
            )
            .map(|p| Path::new(p).join(crate::harness_config::PROJECT_DIR))
            .find(|layer| {
                std::fs::canonicalize(layer.join("skills"))
                    .ok()
                    .is_some_and(|dir| target.starts_with(dir))
            })
            .ok_or("项目技能目录不存在")?;
        root
    };
    let directory = std::fs::canonicalize(layer.join("skills")).map_err(|_| "技能目录不存在")?;
    if !target.starts_with(&directory) {
        return Err("技能文件不在允许的目录内".into());
    }
    let raw = std::fs::read_to_string(&target).map_err(|e| e.to_string())?;
    let (frontmatter, _) = split_skill_source(&raw);
    let mut metadata: serde_yaml::Mapping = frontmatter
        .and_then(|s| serde_yaml::from_str(&s).ok())
        .unwrap_or_default();
    metadata.insert(
        serde_yaml::Value::String("name".into()),
        serde_yaml::Value::String(skill.name.clone()),
    );
    metadata.insert(
        serde_yaml::Value::String("description".into()),
        serde_yaml::Value::String(skill.description.clone()),
    );
    metadata.remove(serde_yaml::Value::String("allowed_tools".into()));
    metadata.insert(
        serde_yaml::Value::String("allowed-tools".into()),
        serde_yaml::to_value(&skill.allowed_tools).map_err(|e| e.to_string())?,
    );
    let content = format!(
        "---\n{}---\n\n{}",
        serde_yaml::to_string(&metadata).map_err(|e| e.to_string())?,
        skill.body
    );
    // Open only the verified existing file. Recheck its canonical target before
    // writing, rejecting changed junction/symlink resolutions from discovery.
    if std::fs::canonicalize(&entry.path).map_err(|e| e.to_string())? != target {
        return Err("技能路径已变化，请重新发现后保存".into());
    }
    std::fs::write(&target, content).map_err(|e| e.to_string())?;
    skill.path = Some(target.to_string_lossy().into_owned());
    Ok(skill)
}

#[tauri::command]
pub fn im_skill_delete(
    name: String,
    state: tauri::State<'_, crate::DbState>,
) -> Result<(), String> {
    let mut conn = state.conn.lock().map_err(|e| e.to_string())?;
    let mut workspace = crate::im_workspace::load(&conn)?.ok_or("请先初始化 IM 配置")?;
    let skills = workspace["skills"].as_array_mut().ok_or("技能配置损坏")?;
    let pos = skills
        .iter()
        .position(|s| s["name"] == name && s["source"] == "custom")
        .ok_or("只能删除自定义技能")?;
    skills.remove(pos);
    for profile in workspace["profiles"].as_array_mut().ok_or("方案配置损坏")? {
        if let Some(names) = profile["skillNames"].as_array_mut() {
            names.retain(|v| v.as_str() != Some(&name));
        }
    }
    crate::im_workspace::save(&mut conn, workspace)?;
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRequest {
    pub profile_id: String,
    pub text: String,
    pub session_id: Option<String>,
}

pub(crate) async fn start_task(
    app: &tauri::AppHandle,
    req: TaskRequest,
    workspace: &Value,
    readonly: bool,
) -> Result<Value, String> {
    if req.text.trim().is_empty() || req.text.len() > 128_000 {
        return Err("任务内容为空或超过 128KB".into());
    }
    let mut config = crate::im_config::build_profile_request(app, workspace, &req.profile_id)?;
    constrain_task_request(&mut config, readonly);
    let session = req
        .session_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{:032x}", rand::random::<u128>()));
    if session.len() > 256 {
        return Err("会话 id 过长".into());
    }
    let origin = serde_json::to_string(&(&req.profile_id, &session)).map_err(|e| e.to_string())?;
    let run_id = crate::im_runtime::start_task(app.clone(), config, req.text, origin).await?;
    Ok(json!({"runId":run_id,"state":"running","text":"","profileId":req.profile_id}))
}

fn constrain_task_request(config: &mut crate::wecom_channel::WecomApplyRequest, readonly: bool) {
    if readonly {
        config.permission = "read".into();
        if let Some(agent) = config.agent.as_mut() {
            agent.permission = "read".into();
            agent.always_allow.clear();
        }
    }
    // Desktop always-allow settings are not authority for a delegated client.
    // Both desktop and external task callers retain the configured permission
    // gate, with every sensitive action asking again as required by that gate.
    if let Some(agent) = config.agent.as_mut() {
        agent.always_allow.clear();
    }
    // A delegated conversation must never start a saved channel scheduler or
    // publish through its notification settings. Generation has its own scoped
    // preview operation and lifecycle.
    config.auto_update_enabled = false;
    config.docgen_poll_release = false;
    config.auto_commit = false;
    config.auto_push = false;
    config.docgen_sync_sources = false;
    config.webhook_url.clear();
    config.webhook_feishu.clear();
    config.webhook_dingtalk.clear();
    config.docgen_agent = None;
    // Do not expose the same application bridge back into its delegated task.
    if let Some(mcp) = config.mcp.as_mut() {
        mcp.retain(|s| !is_self_bridge(&s.command, &s.args));
    }
    if let Some(agent) = config.agent.as_mut() {
        agent.mcp.retain(|s| !is_self_bridge(&s.command, &s.args));
    }
}

pub(crate) fn is_self_bridge(command: &str, args: &str) -> bool {
    ["--im-mcp", crate::im_skill_runtime::FLAG].iter().any(|flag| args.contains(flag) || command.contains(flag))
}

#[tauri::command]
pub async fn im_task_start(app: tauri::AppHandle, req: TaskRequest) -> Result<Value, String> {
    let workspace = {
        let state = app.state::<crate::DbState>();
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        crate::im_workspace::load(&conn)?.ok_or("请先初始化 IM 配置")?
    };
    start_task(&app, req, &workspace, false).await
}

#[tauri::command]
pub async fn im_task_status(app: tauri::AppHandle, run_id: String) -> Result<Value, String> {
    crate::im_runtime::task_status(app, run_id).await
}

#[tauri::command]
pub async fn im_task_cancel(app: tauri::AppHandle, run_id: String) -> Result<(), String> {
    crate::im_runtime::cancel_task(app, run_id).await
}

#[tauri::command]
pub async fn im_task_respond(
    app: tauri::AppHandle,
    run_id: String,
    text: String,
) -> Result<(), String> {
    if text.trim().is_empty() || text.len() > 8_000 {
        return Err("审批回复为空或过长".into());
    }
    crate::im_runtime::task_respond(app, run_id, text).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_catalog_uses_shared_custom_and_omits_disabled_builtins() {
        let workspace = json!({"skills":[{"name":"document-research","source":"builtin","enabled":false,"body":"ignored"},{"name":"custom-doc","source":"custom","description":"shared","enabled":true,"body":"shared full body","allowedTools":["read_file"]}]});
        let mut config = crate::harness_config::HarnessConfig::default();
        apply_catalog_skills(Some(&workspace), None, &mut config);
        assert!(config.skill("document-research").is_none());
        assert_eq!(config.skill("custom-doc").unwrap().body, "shared full body");
        assert_eq!(
            config.skill("custom-doc").unwrap().allowed_tools,
            vec!["read_file"]
        );
    }
    #[test]
    fn enabled_skill_block_uses_workspace_toggles() {
        let workspace = json!({"skills":[{"name":"code-analysis","description":"","body":"","source":"builtin","enabled":false}]});
        let profile = json!({"skillNames":["code-analysis","document-research"]});
        let block = enabled_skill_block(&workspace, &profile, "");
        assert!(!block.contains("### 技能 code-analysis"));
        assert!(block.contains("### 技能 document-research"));
        assert!(builtins().len() >= 6);
    }

    #[test]
    fn enabled_skill_layout_separates_sections_without_heading_body_gaps() {
        let body = "第一行\n\n技能正文内部空行保留";
        let workspace = json!({"skills":[{"name":"layout-a","description":"a","body":body,"source":"custom","enabled":true},{"name":"layout-b","description":"b","body":"第二个技能正文","source":"custom","enabled":true}]});
        let profile = json!({"skillNames":["layout-a","layout-b"]});
        let block = enabled_skill_block(&workspace, &profile, "");
        assert!(
            block.starts_with("\n\n【本能力方案启用的技能】\n### 技能 layout-a · custom\n第一行"),
            "{block}"
        );
        assert!(block.contains(body));
        assert!(
            block.contains("保留\n\n### 技能 layout-b · custom\n第二个技能正文"),
            "{block}"
        );
        assert!(
            !block.ends_with('\n'),
            "host block must not add a trailing empty paragraph"
        );
    }
    #[test]
    fn file_skill_edits_are_canonical_scoped_and_preserve_metadata_and_full_body() {
        let root =
            std::env::temp_dir().join(format!("aw-im-skill-{:032x}", rand::random::<u128>()));
        let dir = root.join(".ai-workbench/skills/example");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("SKILL.md");
        std::fs::write(
            &path,
            format!(
                "---\nname: example\ndescription: old\nmode: code\nwhen-to-use: always\n---\n{}",
                "body ".repeat(2000)
            ),
        )
        .unwrap();
        let workspace = json!({"profiles":[{"config":{"repoPath":root}}],"skills":[]});
        let mut skill = list_skills(Some(&workspace), root.to_str())
            .into_iter()
            .find(|s| s.name == "example")
            .unwrap();
        assert!(skill.body.len() > 8000);
        skill.description = "updated".into();
        skill.body.push_str("edited");
        skill.allowed_tools = vec!["read_file".into()];
        let saved = save_file_skill(skill.clone(), &workspace).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("mode: code") && content.contains("when-to-use: always"));
        assert!(content.contains("updated") && content.ends_with("edited"));
        let outside = root.join("outside.md");
        std::fs::write(&outside, "untouched").unwrap();
        skill.path = Some(outside.to_string_lossy().into_owned());
        assert!(save_file_skill(skill, &workspace).is_err());
        assert_eq!(std::fs::read_to_string(outside).unwrap(), "untouched");
        assert_eq!(saved.source, "project");
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn delegated_task_clears_scheduler_publish_and_ambient_approvals() {
        let mut request:crate::wecom_channel::WecomApplyRequest=serde_json::from_value(json!({"enabled":true,"botId":"","botSecret":"","permission":"full","engine":"dsh","autoUpdateEnabled":true,"docgenPollRelease":true,"autoCommit":true,"autoPush":true,"docgenSyncSources":true,"webhookUrl":"secret","webhookFeishu":"secret","webhookDingtalk":"secret"})).unwrap();
        request.agent=Some(serde_json::from_value(json!({"config":{"name":"test","provider":"openai","apiKey":"","baseUrl":"https://example.invalid","model":"test","temperature":0.2,"maxTokens":1024,"isDefault":false},"permission":"full","alwaysAllow":["command:cmd"]})).unwrap());
        constrain_task_request(&mut request, false);
        assert_eq!(request.permission, "full");
        assert!(request.agent.as_ref().unwrap().always_allow.is_empty());
        constrain_task_request(&mut request, true);
        assert_eq!(request.agent.as_ref().unwrap().permission, "read");
        assert_eq!(request.permission, "read");
        assert!(
            !request.auto_update_enabled
                && !request.docgen_poll_release
                && !request.auto_commit
                && !request.auto_push
                && !request.docgen_sync_sources
        );
        assert!(
            request.webhook_url.is_empty()
                && request.webhook_feishu.is_empty()
                && request.webhook_dingtalk.is_empty()
        );
        assert!(request.docgen_agent.is_none());
    }
    #[test]
    fn recursion_filter_catches_bridge_in_either_command_or_arguments() {
        assert!(is_self_bridge(
            "app.exe",
            "--im-mcp --grant-file secret.json"
        ));
        assert!(is_self_bridge("app.exe --im-mcp", ""));
        assert!(!is_self_bridge("node", "server.js"));
    }
}
