//! 个人微信 iLink 通道：apply / status / restart；DPAPI 存 token；游标落 APPDATA。

use crate::wecom_orchestrator::WecomAgentConfig;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

/// Compatibility marker; all channel state is now account-scoped in ImRuntimeState.
pub struct WeixinState;
pub fn init_state() -> WeixinState {
    WeixinState
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeixinApplyRequest {
    pub enabled: bool,
    /// DPAPI enc:v1:… or plaintext token
    #[serde(default)]
    pub bot_token: String,
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub base_url: String,
    /// Reuse WeCom answer settings
    #[serde(default)]
    pub answer_mode: String,
    #[serde(default)]
    pub doc_dir: String,
    #[serde(default)]
    pub agent: Option<WecomAgentConfig>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeixinStatus {
    pub state: String,
    pub detail: String,
    pub enabled: bool,
    pub bot_id: String,
    pub user_id: String,
    pub base_url: String,
    pub last_error: String,
    pub running: bool,
}

#[tauri::command]
pub async fn weixin_channel_status(
    app: AppHandle,
    _state: State<'_, WeixinState>,
) -> Result<WeixinStatus, String> {
    serde_json::from_value(crate::im_runtime::legacy_weixin_status(&app).await?)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn weixin_channel_apply(
    app: AppHandle,
    _state: State<'_, WeixinState>,
    req: WeixinApplyRequest,
) -> Result<WeixinStatus, String> {
    let config = serde_json::from_value(serde_json::json!({
        "enabled":req.enabled,"botId":"legacy-weixin","botSecret":"virtual-private-text",
        "engine":"tianji","answerMode":req.answer_mode,"docDir":req.doc_dir,
        "workspace":req.agent.as_ref().map(|a|a.repo_path.as_str()).unwrap_or(""),
        "dmPolicy":"allowlist","allowUsers":[req.user_id],"groupPolicy":"disabled","agent":req.agent
    }))
    .map_err(|e| format!("微信旧配置转换失败：{e}"))?;
    crate::im_runtime::legacy_weixin_apply(
        app.clone(),
        crate::im_runtime::BotRequest {
            account_id: "legacy-weixin".into(),
            channel: "weixin".into(),
            profile_id: "legacy-weixin".into(),
            profile_revision: 0,
            config,
            weixin: Some(crate::im_runtime::WeixinCredentials {
                bot_token: req.bot_token,
                bot_id: req.bot_id,
                user_id: req.user_id,
                base_url: req.base_url,
            }),
        },
    )
    .await?;
    serde_json::from_value(crate::im_runtime::legacy_weixin_status(&app).await?)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn weixin_channel_restart(
    app: AppHandle,
    _state: State<'_, WeixinState>,
) -> Result<WeixinStatus, String> {
    crate::im_runtime::im_runtime_restart(app.clone(), "legacy-weixin".into()).await?;
    serde_json::from_value(crate::im_runtime::legacy_weixin_status(&app).await?)
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub fn weixin_protect_secret(plain: String) -> Result<String, String> {
    crate::secret_protect::protect_secret(&plain)
}

#[tauri::command]
pub fn weixin_reveal_secret(stored: String) -> Result<String, String> {
    crate::secret_protect::unprotect_secret(stored.trim())
}

#[cfg(test)]
mod tests {
    #[test]
    fn normalize_modes() {
        assert_eq!(
            crate::wecom_channel::normalize_answer_mode("linked"),
            "linked"
        );
    }
}
