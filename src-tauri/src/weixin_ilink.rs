//! 个人微信 iLink Bot HTTP 协议层（https://ilinkai.weixin.qq.com）。
//!
//! 仅允许 `*.weixin.qq.com` HTTPS；鉴权头 `AuthorizationType: ilink_bot_token` + Bearer。

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes128;
use md5::{Digest as Md5Digest, Md5};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use url::Url;

pub const DEFAULT_BASE_URL: &str = "https://ilinkai.weixin.qq.com";
const CHANNEL_VERSION: &str = "2.4.8";
const BOT_AGENT: &str = "AIWorkbench";
const APP_ID: &str = "bot";
/// 0x00020408 → decimal string, roughly channel 2.4.8
const APP_CLIENT_VERSION: &str = "132104";

const SHORT_TIMEOUT: Duration = Duration::from_secs(20);
const LONG_POLL_TIMEOUT: Duration = Duration::from_secs(40);
const MEDIA_BASE_URL: &str = "https://novac2c.cdn.weixin.qq.com/c2c";
const MAX_MEDIA_BYTES: usize = 12 * 1024 * 1024;
const MAX_OUTBOUND_MEDIA_BYTES: usize = 12 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct IlinkClient {
    pub base_url: String,
    pub token: Option<String>,
}

#[derive(Debug, Clone)]
struct UploadedMedia {
    download_param: String,
    aes_key: [u8; 16],
    plaintext_len: usize,
    ciphertext_len: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QrStart {
    pub qrcode: String,
    pub qrcode_img_content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QrStatus {
    pub status: String,
    pub bot_token: Option<String>,
    pub ilink_bot_id: Option<String>,
    pub ilink_user_id: Option<String>,
    pub baseurl: Option<String>,
    pub redirect_host: Option<String>,
    pub verifycode_length: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WeixinMessage {
    pub seq: Option<i64>,
    pub message_id: Option<Value>,
    pub from_user_id: Option<String>,
    pub to_user_id: Option<String>,
    pub client_id: Option<String>,
    pub create_time_ms: Option<i64>,
    pub session_id: Option<String>,
    pub group_id: Option<String>,
    pub message_type: Option<i32>,
    pub message_state: Option<i32>,
    pub item_list: Option<Vec<MessageItem>>,
    pub context_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MessageItem {
    #[serde(rename = "type")]
    pub item_type: Option<i32>,
    pub text_item: Option<TextItem>,
    pub image_item: Option<ImageItem>,
    pub file_item: Option<FileItem>,
    pub voice_item: Option<VoiceItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TextItem {
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CdnMedia {
    pub encrypt_query_param: Option<String>,
    pub aes_key: Option<String>,
    pub encrypt_type: Option<i32>,
    pub full_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ImageItem {
    pub media: Option<CdnMedia>,
    pub thumb_media: Option<CdnMedia>,
    pub aeskey: Option<String>,
    pub url: Option<String>,
    pub mid_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileItem {
    pub media: Option<CdnMedia>,
    pub file_name: Option<String>,
    pub md5: Option<String>,
    pub len: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VoiceItem {
    pub text: Option<String>,
}

#[derive(Clone)]
struct ReplyTarget {
    client: IlinkClient,
    user: String,
    context: String,
}

fn reply_targets() -> &'static Mutex<HashMap<(String, String), ReplyTarget>> {
    static TARGETS: OnceLock<Mutex<HashMap<(String, String), ReplyTarget>>> = OnceLock::new();
    TARGETS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register_reply_target(bot_id: &str, request_id: &str, client: IlinkClient, user: &str, context: &str) {
    if let Ok(mut targets) = reply_targets().lock() {
        if targets.len() >= 2048 {
            targets.clear();
        }
        targets.insert((bot_id.to_owned(), request_id.to_owned()), ReplyTarget {
            client, user: user.to_owned(), context: context.to_owned(),
        });
    }
}

pub fn remove_reply_target(bot_id: &str, request_id: &str) {
    if let Ok(mut targets) = reply_targets().lock() {
        targets.remove(&(bot_id.to_owned(), request_id.to_owned()));
    }
}

pub async fn send_reply_attachment(
    bot_id: &str,
    request_id: &str,
    name: &str,
    bytes: &[u8],
    image: bool,
) -> Result<String, String> {
    if crate::cancellation::is_cancelled(request_id) {
        return Err("本轮已取消".into());
    }
    let target = reply_targets()
        .lock()
        .map_err(|_| "微信回复目标不可用".to_string())?
        .get(&(bot_id.to_owned(), request_id.to_owned()))
        .cloned()
        .ok_or("微信回复目标已过期，请重新发起问题")?;
    if image {
        target.client.send_image(&target.user, bytes, &target.context).await?;
        Ok(format!("附件已提交微信通道：{name}（尚无收件确认）"))
    } else {
        target.client.send_file(&target.user, bytes, name, &target.context).await?;
        Ok(format!("附件已提交微信通道：{name}（尚无收件确认）"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GetUpdatesResp {
    pub ret: Option<i64>,
    pub errcode: Option<i64>,
    pub errmsg: Option<String>,
    pub msgs: Option<Vec<WeixinMessage>>,
    pub get_updates_buf: Option<String>,
    pub longpolling_timeout_ms: Option<u64>,
}

fn base_info() -> Value {
    json!({
        "channel_version": CHANNEL_VERSION,
        "bot_agent": BOT_AGENT,
    })
}

fn normalize_b64(raw: &str) -> Result<Vec<u8>, String> {
    let mut value = raw.trim().replace('-', "+").replace('_', "/");
    let remainder = value.len() % 4;
    if remainder != 0 {
        value.extend(std::iter::repeat('=').take(4 - remainder));
    }
    B64.decode(value).map_err(|_| "微信媒体密钥编码无效".into())
}

fn decode_media_key(raw: &str) -> Result<[u8; 16], String> {
    let text = raw.trim();
    let is_hex = text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit());
    if is_hex {
        let bytes = (0..16)
            .map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "微信媒体密钥无效")?;
        return bytes.try_into().map_err(|_| "微信媒体密钥长度无效".into());
    }
    let decoded = normalize_b64(text)?;
    if decoded.len() == 16 {
        return decoded.try_into().map_err(|_| "微信媒体密钥长度无效".into());
    }
    if decoded.len() == 32 && decoded.iter().all(|b| b.is_ascii_hexdigit()) {
        let text = std::str::from_utf8(&decoded).map_err(|_| "微信媒体密钥无效")?;
        return decode_media_key(text);
    }
    Err("微信媒体密钥长度无效".into())
}

fn aes_ecb_encrypt(plain: &[u8], key: &[u8; 16]) -> Vec<u8> {
    let pad = 16 - (plain.len() % 16);
    let mut out = plain.to_vec();
    out.extend(std::iter::repeat(pad as u8).take(pad));
    let cipher = Aes128::new_from_slice(key).expect("AES-128 key length");
    for block in out.chunks_exact_mut(16) {
        cipher.encrypt_block(block.into());
    }
    out
}

fn aes_ecb_decrypt(ciphertext: &[u8], key: &[u8; 16]) -> Result<Vec<u8>, String> {
    if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
        return Err("微信媒体密文长度无效".into());
    }
    let cipher = Aes128::new_from_slice(key).map_err(|_| "微信媒体密钥无效")?;
    let mut out = ciphertext.to_vec();
    for block in out.chunks_exact_mut(16) {
        cipher.decrypt_block(block.into());
    }
    let pad = *out.last().ok_or("微信媒体解密结果为空")? as usize;
    if !(1..=16).contains(&pad) || pad > out.len() || out[out.len() - pad..].iter().any(|b| *b as usize != pad) {
        return Err("微信媒体 PKCS#7 填充无效".into());
    }
    out.truncate(out.len() - pad);
    Ok(out)
}

fn safe_cdn_url(raw: &str) -> Result<Url, String> {
    let parsed = Url::parse(raw).map_err(|_| "微信媒体下载地址无效")?;
    if parsed.scheme() != "https"
        || parsed.host_str().map(str::to_ascii_lowercase).as_deref() != Some("novac2c.cdn.weixin.qq.com")
        || !parsed.path().starts_with("/c2c/")
    {
        return Err("微信媒体下载地址不在 CDN 白名单".into());
    }
    Ok(parsed)
}

fn media_url(media: &CdnMedia) -> Result<Url, String> {
    if let Some(full) = media.full_url.as_deref().filter(|s| !s.trim().is_empty()) {
        return safe_cdn_url(full);
    }
    let query = media
        .encrypt_query_param
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or("微信媒体缺少 CDN 下载参数")?;
    Url::parse_with_params(&format!("{MEDIA_BASE_URL}/download"), [("encrypted_query_param", query)])
        .map_err(|_| "微信媒体下载地址无效".into())
}

pub async fn fetch_media(media: &crate::wecom_proto::MediaRef) -> Result<(Vec<u8>, String), String> {
    let url = safe_cdn_url(&media.url)?;
    let response = reqwest::Client::builder()
        .use_rustls_tls()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "微信媒体 HTTP 客户端初始化失败")?
        .get(url)
        .send()
        .await
        .map_err(|_| "微信媒体下载失败，请重新发送")?;
    if !response.status().is_success() {
        return Err(format!("微信媒体下载失败：HTTP {}", response.status().as_u16()));
    }
    if response.content_length().is_some_and(|n| n > MAX_MEDIA_BYTES as u64) {
        return Err("微信媒体超过 12 MiB 限制".into());
    }
    let content_type = response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("application/octet-stream").split(';').next().unwrap_or("application/octet-stream").to_string();
    let bytes = response.bytes().await.map_err(|_| "微信媒体读取失败，请重新发送")?;
    if bytes.len() > MAX_MEDIA_BYTES {
        return Err("微信媒体超过 12 MiB 限制".into());
    }
    let key = decode_media_key(media.aeskey.as_deref().ok_or("微信媒体缺少解密密钥")?)?;
    let plain = aes_ecb_decrypt(&bytes, &key)?;
    let media_type = crate::wecom_media::sniff_media_type(&plain).unwrap_or(&content_type).to_string();
    Ok((plain, media_type))
}

/// Only HTTPS hosts under weixin.qq.com (incl. subdomains).
pub fn assert_weixin_https(url: &str) -> Result<Url, String> {
    let parsed = Url::parse(url.trim()).map_err(|e| format!("非法 URL：{e}"))?;
    if parsed.scheme() != "https" {
        return Err("微信通道只允许 HTTPS".into());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "URL 缺少 host".to_string())?
        .to_ascii_lowercase();
    let ok = host == "weixin.qq.com" || host.ends_with(".weixin.qq.com");
    if !ok {
        return Err(format!("URL 不在微信域名白名单：{host}"));
    }
    Ok(parsed)
}

pub fn normalize_base_url(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    let u = if t.is_empty() {
        DEFAULT_BASE_URL.to_string()
    } else {
        t.trim_end_matches('/').to_string()
    };
    let parsed = assert_weixin_https(&u)?;
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

fn random_uin_header() -> String {
    let mut buf = [0u8; 4];
    rand::rng().fill_bytes(&mut buf);
    let n = u32::from_le_bytes(buf);
    B64.encode(n.to_string().as_bytes())
}

impl IlinkClient {
    pub fn new(base_url: &str, token: Option<String>) -> Result<Self, String> {
        Ok(Self {
            base_url: normalize_base_url(base_url)?,
            token,
        })
    }

    fn client_short(&self) -> Result<reqwest::Client, String> {
        reqwest::Client::builder()
            .timeout(SHORT_TIMEOUT)
            .build()
            .map_err(|e| format!("HTTP 客户端失败：{e}"))
    }

    fn client_long(&self) -> Result<reqwest::Client, String> {
        reqwest::Client::builder()
            .timeout(LONG_POLL_TIMEOUT)
            .build()
            .map_err(|e| format!("HTTP 客户端失败：{e}"))
    }

    fn endpoint(&self, path: &str) -> Result<String, String> {
        let base = self.base_url.trim_end_matches('/');
        let full = format!("{base}/{}", path.trim_start_matches('/'));
        let _ = assert_weixin_https(&full)?;
        Ok(full)
    }

    fn apply_common_headers(
        &self,
        req: reqwest::RequestBuilder,
        with_auth: bool,
    ) -> reqwest::RequestBuilder {
        let mut req = req
            .header("Content-Type", "application/json")
            .header("iLink-App-Id", APP_ID)
            .header("iLink-App-ClientVersion", APP_CLIENT_VERSION)
            .header("AuthorizationType", "ilink_bot_token")
            .header("X-WECHAT-UIN", random_uin_header());
        if with_auth {
            if let Some(tok) = &self.token {
                if !tok.is_empty() {
                    req = req.header("Authorization", format!("Bearer {tok}"));
                }
            }
        }
        req
    }

    pub async fn get_bot_qrcode(&self) -> Result<QrStart, String> {
        let url = format!("{}?bot_type=3", self.endpoint("ilink/bot/get_bot_qrcode")?);
        let client = self.client_short()?;
        let resp = self
            .apply_common_headers(client.post(&url), false)
            .json(&json!({ "local_token_list": [] }))
            .send()
            .await
            .map_err(|e| format!("申请微信二维码失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!("申请微信二维码 HTTP {}", resp.status()));
        }
        let v: Value = resp
            .json()
            .await
            .map_err(|e| format!("二维码响应解析失败：{e}"))?;
        let qrcode = v
            .get("qrcode")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "二维码响应缺少 qrcode".to_string())?
            .to_string();
        let content = v
            .get("qrcode_img_content")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "二维码响应缺少 qrcode_img_content".to_string())?
            .to_string();
        Ok(QrStart {
            qrcode,
            qrcode_img_content: content,
        })
    }

    pub async fn get_qrcode_status(
        &self,
        qrcode: &str,
        verify_code: Option<&str>,
    ) -> Result<QrStatus, String> {
        let mut url = format!(
            "{}?qrcode={}",
            self.endpoint("ilink/bot/get_qrcode_status")?,
            urlencoding_encode(qrcode)
        );
        if let Some(code) = verify_code.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&verify_code=");
            url.push_str(&urlencoding_encode(code));
        }
        let client = self.client_short()?;
        // QR status: app headers only, no Authorization / UIN per protocol notes.
        let resp = client
            .get(&url)
            .header("iLink-App-Id", APP_ID)
            .header("iLink-App-ClientVersion", APP_CLIENT_VERSION)
            .send()
            .await
            .map_err(|e| format!("轮询微信扫码失败：{e}"))?;
        if !resp.status().is_success() {
            // Treat transport blips as wait
            return Ok(QrStatus {
                status: "wait".into(),
                bot_token: None,
                ilink_bot_id: None,
                ilink_user_id: None,
                baseurl: None,
                redirect_host: None,
                verifycode_length: None,
            });
        }
        let v: Value = resp
            .json()
            .await
            .map_err(|e| format!("扫码状态解析失败：{e}"))?;
        Ok(QrStatus {
            status: v
                .get("status")
                .and_then(|x| x.as_str())
                .unwrap_or("wait")
                .to_string(),
            bot_token: v
                .get("bot_token")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            ilink_bot_id: v
                .get("ilink_bot_id")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            ilink_user_id: v
                .get("ilink_user_id")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            baseurl: v
                .get("baseurl")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            redirect_host: v
                .get("redirect_host")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            verifycode_length: v
                .get("verifycode_length")
                .and_then(|x| x.as_u64())
                .map(|n| n as u32),
        })
    }

    pub async fn get_updates(&self, cursor: &str) -> Result<GetUpdatesResp, String> {
        let url = self.endpoint("ilink/bot/getupdates")?;
        let client = self.client_long()?;
        let body = json!({
            "get_updates_buf": cursor,
            "base_info": base_info(),
        });
        let result = self
            .apply_common_headers(client.post(&url), true)
            .json(&body)
            .send()
            .await;
        match result {
            Ok(resp) => {
                if !resp.status().is_success() {
                    return Err(format!("getupdates HTTP {}", resp.status()));
                }
                resp.json()
                    .await
                    .map_err(|e| format!("getupdates 解析失败：{e}"))
            }
            Err(e) if e.is_timeout() || e.is_request() => Ok(GetUpdatesResp {
                ret: Some(0),
                msgs: Some(vec![]),
                get_updates_buf: Some(cursor.to_string()),
                ..Default::default()
            }),
            Err(e) => Err(format!("getupdates 失败：{e}")),
        }
    }

    pub async fn send_text(
        &self,
        to_user_id: &str,
        text: &str,
        context_token: &str,
    ) -> Result<(), String> {
        if context_token.trim().is_empty() {
            return Err("缺少 context_token，无法投递微信消息（需用户先发一条）".into());
        }
        let url = self.endpoint("ilink/bot/sendmessage")?;
        let client = self.client_short()?;
        let client_id = format!("awb-{}", uuid_like());
        let body = json!({
            "msg": {
                "from_user_id": "",
                "to_user_id": to_user_id,
                "client_id": client_id,
                "message_type": 2,
                "message_state": 2,
                "context_token": context_token,
                "item_list": [{
                    "type": 1,
                    "text_item": { "text": text }
                }]
            },
            "base_info": base_info(),
        });
        let resp = self
            .apply_common_headers(client.post(&url), true)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("sendmessage 失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!("sendmessage HTTP {}", resp.status()));
        }
        let v: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        if let Some(ret) = v.get("ret").and_then(|x| x.as_i64()) {
            if ret != 0 {
                let errmsg = v.get("errmsg").and_then(|x| x.as_str()).unwrap_or("(none)");
                return Err(format!("sendmessage ret={ret} errmsg={errmsg}"));
            }
        }
        Ok(())
    }

    /// Split long replies into chunks under ~1800 chars (WeChat IM friendly).
    pub async fn send_text_chunked(
        &self,
        to_user_id: &str,
        text: &str,
        context_token: &str,
    ) -> Result<usize, String> {
        let chunks = chunk_text(text, 1800);
        for part in &chunks {
            self.send_text(to_user_id, part, context_token).await?;
        }
        Ok(chunks.len())
    }

    async fn upload_media(&self, to_user_id: &str, bytes: &[u8], media_type: i32) -> Result<UploadedMedia, String> {
        if bytes.is_empty() || bytes.len() > MAX_OUTBOUND_MEDIA_BYTES {
            return Err("微信附件为空或超过 12 MiB 限制".into());
        }
        let mut aes_key = [0u8; 16];
        let mut file_key = [0u8; 16];
        rand::rng().fill_bytes(&mut aes_key);
        rand::rng().fill_bytes(&mut file_key);
        let filekey = hex_encode(file_key);
        let ciphertext = aes_ecb_encrypt(bytes, &aes_key);
        let digest = Md5::digest(bytes);
        let url = self.endpoint("ilink/bot/getuploadurl")?;
        let body = json!({
            "filekey": filekey,
            "media_type": media_type,
            "to_user_id": to_user_id,
            "rawsize": bytes.len(),
            "rawfilemd5": format!("{digest:x}"),
            "filesize": ciphertext.len(),
            "no_need_thumb": true,
            "aeskey": hex_encode(aes_key),
            "base_info": base_info(),
        });
        let client = self.client_short()?;
        let response = self
            .apply_common_headers(client.post(&url), true)
            .json(&body)
            .send()
            .await
            .map_err(|_| "微信附件上传地址申请失败，请稍后重试".to_string())?;
        if !response.status().is_success() {
            return Err(format!("微信附件上传地址申请失败：HTTP {}", response.status().as_u16()));
        }
        let value: Value = response
            .json()
            .await
            .map_err(|_| "微信附件上传地址响应无效".to_string())?;
        if value.get("ret").and_then(Value::as_i64).is_some_and(|ret| ret != 0) {
            return Err("微信附件上传地址申请被拒绝".into());
        }
        let upload_url = value
            .get("upload_full_url")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| value.get("upload_param").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(|param| format!("{MEDIA_BASE_URL}/upload?encrypted_query_param={}&filekey={}", urlencoding_encode(param), urlencoding_encode(&filekey))))
            .ok_or("微信附件上传地址响应缺少上传参数")?;
        let upload_url = safe_cdn_url(&upload_url)?;
        let upload_response = client
            .post(upload_url)
            .header("Content-Type", "application/octet-stream")
            .body(ciphertext.clone())
            .send()
            .await
            .map_err(|_| "微信附件上传失败，请稍后重试".to_string())?;
        if !upload_response.status().is_success() {
            return Err(format!("微信附件上传失败：HTTP {}", upload_response.status().as_u16()));
        }
        let download_param = upload_response
            .headers()
            .get("x-encrypted-param")
            .and_then(|v| v.to_str().ok())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .ok_or("微信附件上传响应缺少下载参数")?;
        Ok(UploadedMedia {
            download_param,
            aes_key,
            plaintext_len: bytes.len(),
            ciphertext_len: ciphertext.len(),
        })
    }

    async fn send_media(
        &self,
        to_user_id: &str,
        context_token: &str,
        media: UploadedMedia,
        filename: Option<&str>,
        image: bool,
    ) -> Result<(), String> {
        if context_token.trim().is_empty() {
            return Err("缺少 context_token，无法投递微信附件（需用户先发一条）".into());
        }
        let media_value = json!({
            "encrypt_query_param": media.download_param,
            "aes_key": B64.encode(media.aes_key),
            "encrypt_type": 1,
        });
        let item = if image {
            json!({ "type": 2, "image_item": { "media": media_value, "mid_size": media.ciphertext_len } })
        } else {
            json!({ "type": 4, "file_item": { "media": media_value, "file_name": filename.unwrap_or("attachment"), "len": media.plaintext_len.to_string() } })
        };
        let url = self.endpoint("ilink/bot/sendmessage")?;
        let body = json!({
            "msg": {
                "from_user_id": "", "to_user_id": to_user_id,
                "client_id": format!("awb-{}", uuid_like()), "message_type": 2,
                "message_state": 2, "context_token": context_token, "item_list": [item]
            },
            "base_info": base_info(),
        });
        let client = self.client_short()?;
        let response = self
            .apply_common_headers(client.post(&url), true)
            .json(&body)
            .send()
            .await
            .map_err(|_| "微信附件消息发送失败，请稍后重试".to_string())?;
        if !response.status().is_success() {
            return Err(format!("微信附件消息发送失败：HTTP {}", response.status().as_u16()));
        }
        let value: Value = response.json().await.unwrap_or_else(|_| json!({}));
        if value.get("ret").and_then(Value::as_i64).is_some_and(|ret| ret != 0) {
            return Err("微信附件消息被通道拒绝".into());
        }
        Ok(())
    }

    pub async fn send_image(&self, to_user_id: &str, bytes: &[u8], context_token: &str) -> Result<(), String> {
        let uploaded = self.upload_media(to_user_id, bytes, 1).await?;
        self.send_media(to_user_id, context_token, uploaded, None, true).await
    }

    pub async fn send_file(&self, to_user_id: &str, bytes: &[u8], filename: &str, context_token: &str) -> Result<(), String> {
        let uploaded = self.upload_media(to_user_id, bytes, 3).await?;
        self.send_media(to_user_id, context_token, uploaded, Some(filename), false).await
    }
}

fn urlencoding_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn hex_encode(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn uuid_like() -> String {
    let mut buf = [0u8; 16];
    rand::rng().fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn chunk_text(text: &str, max_chars: usize) -> Vec<String> {
    if text.chars().count() <= max_chars {
        return vec![text.to_string()];
    }
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut n = 0usize;
    for ch in text.chars() {
        if n >= max_chars {
            out.push(std::mem::take(&mut buf));
            n = 0;
        }
        buf.push(ch);
        n += 1;
    }
    if !buf.is_empty() {
        out.push(buf);
    }
    out
}

pub fn extract_text(msg: &WeixinMessage) -> String {
    let mut parts = Vec::new();
    if let Some(items) = &msg.item_list {
        for it in items {
            if it.item_type.unwrap_or(0) == 1 {
                if let Some(t) = it.text_item.as_ref().and_then(|x| x.text.clone()) {
                    if !t.trim().is_empty() {
                        parts.push(t);
                    }
                }
            }
        }
    }
    parts.join("\n")
}

fn cdn_media_ref(kind: &str, media: &CdnMedia, aeskey: Option<&str>, filename: Option<String>) -> Option<crate::wecom_proto::MediaRef> {
    let url = if let Some(full) = media.full_url.as_deref().filter(|s| !s.trim().is_empty()) {
        full.to_owned()
    } else {
        let query = media.encrypt_query_param.as_deref()?.trim();
        format!("{MEDIA_BASE_URL}/download?encrypted_query_param={}", urlencoding_encode(query))
    };
    let key = aeskey
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| media.aes_key.clone().filter(|s| !s.trim().is_empty()));
    Some(crate::wecom_proto::MediaRef {
        kind: kind.to_owned(),
        protocol: "weixin".into(),
        url,
        media_id: None,
        filename,
        aeskey: key,
    })
}

pub fn extract_media(msg: &WeixinMessage) -> (Vec<crate::wecom_proto::MediaRef>, Option<String>) {
    let mut media = Vec::new();
    let mut unsupported = None;
    for item in msg.item_list.as_deref().unwrap_or_default() {
        match item.item_type.unwrap_or_default() {
            2 => {
                let Some(image) = item.image_item.as_ref() else { unsupported = Some("个人微信图片缺少媒体引用，请重新发送。".to_owned()); continue; };
                let reference = image.media.as_ref().and_then(|m| cdn_media_ref("image", m, image.aeskey.as_deref(), None))
                    .or_else(|| image.thumb_media.as_ref().and_then(|m| cdn_media_ref("image", m, image.aeskey.as_deref(), None)));
                if let Some(reference) = reference { media.push(reference); } else { unsupported = Some("个人微信图片缺少可下载引用，请重新发送。".to_owned()); }
            }
            4 => {
                let Some(file) = item.file_item.as_ref() else { unsupported = Some("个人微信文件缺少媒体引用，请重新发送。".to_owned()); continue; };
                if let Some(reference) = file.media.as_ref().and_then(|m| cdn_media_ref("file", m, None, file.file_name.clone())) { media.push(reference); } else { unsupported = Some("个人微信文件缺少可下载引用，请重新发送。".to_owned()); }
            }
            3 => {
                if item.voice_item.as_ref().and_then(|v| v.text.as_deref()).is_none_or(|v| v.trim().is_empty()) {
                    unsupported = Some("个人微信语音暂未提供可用转写，请发送文字、图片或文件。".to_owned());
                }
            }
            5 => unsupported = Some("个人微信暂不支持视频输入，请发送图片、文件或文字。".to_owned()),
            other if other != 1 && other != 0 => unsupported = Some("个人微信暂不支持该消息类型，请发送文字、图片或文件。".to_owned()),
            _ => {}
        }
    }
    (media, unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelist_accepts_ilink_host() {
        assert!(assert_weixin_https("https://ilinkai.weixin.qq.com/ilink/bot/x").is_ok());
        assert!(assert_weixin_https("http://ilinkai.weixin.qq.com").is_err());
        assert!(assert_weixin_https("https://evil.example.com").is_err());
    }

    #[test]
    fn chunk_splits_long() {
        let s: String = "你".repeat(2000);
        let parts = chunk_text(&s, 1800);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].chars().count(), 1800);
    }

    #[test]
    fn extract_text_from_items() {
        let msg = WeixinMessage {
            item_list: Some(vec![MessageItem {
                item_type: Some(1),
                text_item: Some(TextItem {
                    text: Some("hello".into()),
                }),
                image_item: None,
                file_item: None,
                voice_item: None,
            }]),
            ..Default::default()
        };
        assert_eq!(extract_text(&msg), "hello");
    }

    #[test]
    fn media_key_accepts_hex_and_base64_forms() {
        let raw = "00112233445566778899aabbccddeeff";
        assert_eq!(decode_media_key(raw).unwrap(), [0, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]);
        assert_eq!(decode_media_key(&B64.encode(raw.as_bytes())).unwrap(), decode_media_key(raw).unwrap());
    }

    #[test]
    fn aes_ecb_round_trip_uses_pkcs7() {
        let key = [7u8; 16];
        let input = b"synthetic-weixin-media";
        let encrypted = aes_ecb_encrypt(input, &key);
        assert_eq!(encrypted.len() % 16, 0);
        assert_eq!(aes_ecb_decrypt(&encrypted, &key).unwrap(), input);
    }

    #[test]
    fn extracts_weixin_image_and_file_references() {
        let msg = WeixinMessage {
            item_list: Some(vec![
                MessageItem {
                    item_type: Some(2),
                    image_item: Some(ImageItem {
                        media: Some(CdnMedia { encrypt_query_param: Some("img-param".into()), ..Default::default() }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                MessageItem {
                    item_type: Some(4),
                    file_item: Some(FileItem {
                        media: Some(CdnMedia { encrypt_query_param: Some("file-param".into()), ..Default::default() }),
                        file_name: Some("error.log".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };
        let (items, error) = extract_media(&msg);
        assert!(error.is_none());
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].protocol, "weixin");
        assert_eq!(items[1].filename.as_deref(), Some("error.log"));
    }

    #[test]
    fn normalize_default_base() {
        assert_eq!(normalize_base_url("").unwrap(), DEFAULT_BASE_URL);
    }

    #[tokio::test]
    async fn send_requires_context_token() {
        let c = IlinkClient::new("", Some("tok".into())).unwrap();
        let err = c.send_text("user", "hi", "").await.unwrap_err();
        assert!(err.contains("context_token"));
    }
}
