//! Workbench-owned B1 operations. Production confirmation is parsed only at IM ingress.
use crate::{im_connector_route as connectors, skill_packages::ManagedSkill};
use reqwest::{header, Client, StatusCode, Url};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const PROD_SKILL: &str = "steel-b1-prod-compensation";
const TEST_SKILL: &str = "steel-b1-e2e-test";
const LOG_SKILL: &str = "pmys-skywalking-logs";
const TEST_AUTH_CHANGED: &str = "该联调任务的连接器、配置或授权已变化，无法按原连接器核查。";
const REPORT_PATH: &str = "/nlp/B1/steel/callback";
const REPORT_SERVICE_PATH: &str = "/pmys.saas.report.service/nlp/B1/steel/callback";
const CONFIRM_PREFIX: &str = "确认执行补偿 ";
const APPROVAL_MS: i64 = 300_000;
const EVIDENCE_AGE_MS: i64 = 120_000;
const MAX_JSON: usize = 4 * 1024 * 1024;
const MAX_UPLOAD: usize = 12 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(crate) struct Inbound<'a> {
    pub account_id: &'a str,
    pub bot: &'a str,
    pub session: &'a str,
    pub user: &'a str,
    pub message_id: &'a str,
    pub request_id: &'a str,
    pub text: &'a str,
    pub plain_private: bool,
    pub arrived_ms: i64,
    pub previous_message_id: Option<&'a str>,
}

impl Inbound<'_> {
    fn owner(&self) -> String {
        digest(&json!([self.account_id, self.bot, self.session, self.user]))
    }

    fn real_scope(&self) -> bool {
        !self.account_id.is_empty()
            && !self.bot.is_empty()
            && !self.session.is_empty()
            && !self.user.is_empty()
            && !self.message_id.is_empty()
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn digest(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 181
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn safe_label(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.len() <= limit && !s.chars().any(char::is_control)
}

fn contains(array: &Value, value: &str) -> bool {
    array
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(value)))
}

fn db_error(_: rusqlite::Error) -> String {
    "B1 本机状态不可用，请检查工作台数据库。".into()
}

fn schema(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS im_b1_previews (
            owner TEXT PRIMARY KEY, origin TEXT NOT NULL, created INTEGER NOT NULL,
            delivered INTEGER, message_id TEXT NOT NULL, authorization TEXT NOT NULL,
            confirmation TEXT, draft TEXT);
         CREATE TABLE IF NOT EXISTS im_b1_sends (
            message_id TEXT PRIMARY KEY, request_id TEXT NOT NULL, target TEXT NOT NULL,
            proof TEXT NOT NULL, attempted_at INTEGER NOT NULL, state TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS im_b1_test_runs (
            request_id TEXT PRIMARY KEY, owner TEXT NOT NULL, authorization TEXT NOT NULL,
            inbound_id TEXT NOT NULL, resource TEXT NOT NULL, created INTEGER NOT NULL,
            state TEXT NOT NULL, task_id TEXT, callbacks INTEGER NOT NULL DEFAULT 0,
            row_count INTEGER, callback_digest TEXT, connector_id TEXT,
            UNIQUE(owner,inbound_id));
         CREATE INDEX IF NOT EXISTS im_b1_test_resource ON im_b1_test_runs(resource,state);",
    )
    .map_err(db_error)?;
    let has_connector_id = |db: &Connection| {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('im_b1_test_runs') WHERE name='connector_id')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .map_err(db_error)
    };
    if !has_connector_id(db)? {
        let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
            .map_err(db_error)?;
        if !has_connector_id(&tx)? {
            tx.execute(
                "ALTER TABLE im_b1_test_runs ADD COLUMN connector_id TEXT",
                [],
            )
            .map_err(db_error)?;
        }
        tx.commit().map_err(db_error)?;
    }
    Ok(())
}

fn with_db<T>(
    app: &AppHandle,
    f: impl FnOnce(&mut Connection) -> Result<T, String>,
) -> Result<T, String> {
    let state = app.state::<crate::DbState>();
    let mut db = state.conn.lock().map_err(|_| "B1 本机状态锁不可用。")?;
    schema(&db)?;
    f(&mut db)
}

#[derive(Clone, Copy)]
enum Kind {
    Production,
    Test,
}

impl Kind {
    fn connector(self) -> &'static str {
        match self {
            Self::Production => "b1-production",
            Self::Test => "b1-test",
        }
    }

    fn skill(self) -> &'static str {
        match self {
            Self::Production => PROD_SKILL,
            Self::Test => TEST_SKILL,
        }
    }
}

#[derive(Clone)]
struct Authorization {
    connector_id: String,
    fingerprint: String,
    config: Value,
    write_allowed: bool,
}

#[derive(Clone, Copy)]
enum Route<'a> {
    Production,
    TestSubmit {
        selector: Option<&'a str>,
        upload: bool,
    },
    TestRun {
        connector_id: Option<&'a str>,
        fingerprint: &'a str,
    },
}

impl Route<'_> {
    fn kind(self) -> Kind {
        match self {
            Self::Production => Kind::Production,
            Self::TestSubmit { .. } | Self::TestRun { .. } => Kind::Test,
        }
    }
}

fn authorize(
    db: &Connection,
    inbound: &Inbound<'_>,
    profile_id: &str,
    binding_revision: u64,
    route: Route<'_>,
) -> Result<Authorization, String> {
    let result = (|| {
        let workspace = if inbound.account_id == crate::b1_desktop::ID
            && inbound.bot == crate::b1_desktop::ID && profile_id == crate::b1_desktop::ID {
            crate::b1_desktop::workspace(db, binding_revision, inbound.user)?
        } else {
            crate::im_workspace::load(db)?.ok_or("IM 配置尚未初始化。")?
        };
        let mut authorization = authorize_route(
            &workspace,
            inbound,
            profile_id,
            binding_revision,
            route,
            |skill| crate::skill_packages::entry_document(skill).map(|_| ()),
        )?;
        if inbound.account_id == crate::b1_desktop::ID && matches!(route, Route::Production) {
            authorization.write_allowed = false;
        }
        Ok(authorization)
    })();
    if matches!(route, Route::TestRun { .. }) {
        result.map_err(|_| TEST_AUTH_CHANGED.into())
    } else {
        result
    }
}

fn authorize_route(
    workspace: &Value,
    inbound: &Inbound<'_>,
    profile_id: &str,
    binding_revision: u64,
    route: Route<'_>,
    check_document: impl Fn(&ManagedSkill) -> Result<(), String>,
) -> Result<Authorization, String> {
    let kind = route.kind();
    let account = workspace["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|account| account["id"] == inbound.account_id)
        .filter(|account| {
            account["enabled"] == true
                && account["profileId"] == profile_id
                && account["bindingRevision"].as_u64().unwrap_or_default() == binding_revision
        })
        .ok_or("机器人运行绑定已失效，请刷新后重新发起。")?;
    let profile = workspace["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|profile| profile["id"] == profile_id)
        .ok_or("未找到当前能力方案。")?;
    let packages = crate::skill_packages::bound_packages(workspace, profile)?;
    let skill = packages
        .iter()
        .find(|package| package.name == kind.skill())
        .ok_or("当前方案未绑定此技能包，或技能已停用、更新待复核。")?;
    check_document(skill)?;
    if matches!(route, Route::Production) {
        if !skill.dependencies.iter().any(|name| name == LOG_SKILL) {
            return Err("生产补偿技能未声明所需的 SkyWalking 日志技能依赖。".into());
        }
        for name in &skill.dependencies {
            let dependency = packages
                .iter()
                .find(|other| other.name == *name && other.id != skill.id)
                .ok_or("生产补偿依赖未启用或未绑定当前版本。")?;
            check_document(dependency)?;
        }
    }
    let can_edit = matches!(
        text(&profile["config"], "permission"),
        "workspace" | "review" | "full"
    );
    let bound = connectors::bound(workspace, profile, kind.connector());
    // Keep the original digest inputs so pre-migration rows can identify their connector.
    let fingerprint = |connector: &Value| {
        digest(&json!([
            account,
            profile["id"],
            profile["revision"],
            skill.id,
            skill.version,
            connector
        ]))
    };
    let connector = match route {
        Route::Production => match bound.as_slice() {
            [connector] => {
                check_destination(connector, inbound.user, false)?;
                *connector
            }
            [] => return Err("当前方案缺少 B1 生产连接器。".into()),
            _ => return Err("当前方案绑定了多个 B1 生产连接器，请修正配置后再试。".into()),
        },
        Route::TestSubmit { selector, upload } => {
            if !can_edit {
                return Err("提交联调任务需要可执行操作的 IM 方案。".into());
            }
            select_test_connector(&bound, inbound.user, selector, upload)?
        }
        Route::TestRun {
            connector_id,
            fingerprint: expected,
        } => {
            let mut matching = bound.into_iter().filter(|connector| {
                connector_id.is_none_or(|id| text(connector, "id") == id)
                    && fingerprint(connector) == expected
                    && check_destination(connector, inbound.user, false).is_ok()
            });
            let connector = matching.next().ok_or(TEST_AUTH_CHANGED)?;
            if matching.next().is_some() {
                return Err(TEST_AUTH_CHANGED.into());
            }
            connector
        }
    };
    let config = &connector["config"];
    let write_allowed = can_edit
        && match kind {
            Kind::Production => {
                config["sendEnabled"] == true
                    && crate::im_workspace::installation_host()
                        .is_some_and(|host| config["sendHost"] == host)
            }
            Kind::Test => true,
        };
    Ok(Authorization {
        connector_id: text(connector, "id").to_owned(),
        fingerprint: fingerprint(connector),
        config: config.clone(),
        write_allowed,
    })
}

fn check_destination(connector: &Value, user: &str, upload: bool) -> Result<(), String> {
    if !connectors::enabled(connector) {
        return Err("该 B1 连接器已停用。".into());
    }
    let config = &connector["config"];
    if !contains(&config["operators"], user) {
        return Err("当前操作者未在该 B1 连接器的操作员名单中。".into());
    }
    check_connector(connector)?;
    if upload && text(config, "uploadAddr").is_empty() {
        return Err("请先为该测试连接器配置隔离测试 Platform 上传地址。".into());
    }
    Ok(())
}

fn select_test_connector<'a>(
    bound: &[&'a Value],
    user: &str,
    selector: Option<&str>,
    upload: bool,
) -> Result<&'a Value, String> {
    match (bound, selector) {
        ([], _) => return Err("当前方案缺少 B1 测试连接器。".into()),
        ([connector], None) => {
            check_destination(connector, user, upload)?;
            return Ok(connector);
        }
        (_, Some(selector)) => {
            if let Some(connector) = bound
                .iter()
                .copied()
                .find(|connector| connectors::token(text(connector, "id")) == selector)
            {
                check_destination(connector, user, upload)?;
                return Ok(connector);
            }
        }
        _ => {}
    }
    let choices = connectors::choices(
        bound
            .iter()
            .copied()
            .filter(|c| check_destination(c, user, upload).is_ok()),
    );
    if choices.is_empty() {
        return Err("当前方案没有可用且已授权的 B1 测试连接器。".into());
    }
    let summary = if selector.is_some() {
        "该标识不属于当前方案绑定的 B1 测试连接器。"
    } else {
        "当前方案绑定了多个 B1 测试连接器。"
    };
    Err(format!("{summary} 请在指令末尾明确选择连接器。\n{choices}"))
}

fn client() -> Result<Client, String> {
    Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .resolve("localhost", (std::net::Ipv4Addr::LOCALHOST, 0).into())
        .build()
        .map_err(|_| "B1 HTTP 客户端不可用。".into())
}

fn local_host(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Some(url::Host::Domain(host)) => host.trim_end_matches('.') == "localhost",
        None => false,
    }
}

fn parse_endpoint(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|_| "B1 连接器地址无效。")?;
    if url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
    {
        return Err("B1 连接器地址不能带凭据、查询参数或片段。".into());
    }
    Ok(url)
}

fn endpoint(raw: &str, permit_local_http: bool) -> Result<Url, String> {
    let url = parse_endpoint(raw)?;
    if url.scheme() == "https" || (permit_local_http && url.scheme() == "http" && local_host(&url))
    {
        Ok(url)
    } else {
        Err("B1 连接器地址须使用 HTTPS，隔离测试允许回环 HTTP。".into())
    }
}

fn report_endpoint(config: &Value) -> Result<Url, String> {
    let url = endpoint(text(config, "addr"), false)?;
    if local_host(&url) || !matches!(url.path(), REPORT_PATH | REPORT_SERVICE_PATH) {
        return Err("生产 Report 必须是专用 HTTPS 回调地址。".into());
    }
    Ok(url)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EvidenceMode {
    Local,
    External,
}

/// Resolve the evidence transport without making the common configuration
/// repeat the same endpoint in several fields.  Existing explicit `local` and
/// `external` values keep their meaning.  `auto` (and an omitted value) uses
/// the shared endpoint when present, otherwise falls back to the pair of
/// local endpoints for the selected environment.  It still fails closed when
/// neither form is configured; an operation must never run without evidence.
fn evidence_mode(config: &Value, kind: Kind) -> Result<EvidenceMode, String> {
    match text(config, "evidenceMode") {
        "local" => Ok(EvidenceMode::Local),
        "external" => Ok(EvidenceMode::External),
        "" | "auto" => {
            if !text(config, "evidenceUrl").trim().is_empty() {
                return Ok(EvidenceMode::External);
            }
            let (first, second) = match kind {
                Kind::Test => ("preflightUrl", "taskUrl"),
                Kind::Production => ("productionEvidenceUrl", "verificationUrl"),
            };
            if !text(config, first).trim().is_empty() && !text(config, second).trim().is_empty()
            {
                Ok(EvidenceMode::Local)
            } else {
                Err("请先在能力中心配置对应的 B1 证据服务。".into())
            }
        }
        _ => Err("B1 查证方式无效，请选择自动、已有证据服务或本机查证接口。".into()),
    }
}

fn evidence_endpoint(config: &Value, kind: Kind) -> Result<Url, String> {
    let mode = evidence_mode(config, kind)?;
    let field = if mode == EvidenceMode::Local {
        match kind { Kind::Test => "preflightUrl", Kind::Production => "productionEvidenceUrl" }
    } else { "evidenceUrl" };
    let url = endpoint(text(config, field), matches!(kind, Kind::Test))
        .map_err(|_| "请先在能力中心配置对应的 B1 证据服务。")?;
    if matches!(kind, Kind::Production) && local_host(&url) {
        return Err("生产证据服务必须是已授权的非回环 HTTPS 服务。".into());
    }
    if url.scheme() != "https" && !text(config, "header").is_empty() {
        return Err("B1 证据服务使用认证时需配置 HTTPS。".into());
    }
    Ok(url)
}

pub(crate) fn check_connector(connector: &Value) -> Result<(), String> {
    let config = &connector["config"];
    let kind = match text(connector, "kind") {
        "b1-production" => {
            report_endpoint(config)?;
            authorization_header(config, "reportHeader")?;
            if config
                .get("sendEnabled")
                .is_some_and(|enabled| !enabled.is_boolean())
            {
                return Err("生产发送开关配置无效。".into());
            }
            Kind::Production
        }
        "b1-test" => {
            let assistant = assistant_endpoint(config)?;
            if !local_host(&assistant) {
                let evidence_url = evidence_endpoint(config, Kind::Test)?;
                if evidence_url.scheme() != "https" || local_host(&evidence_url) {
                    return Err("远程 Assistant 需要可接收回调的非回环 HTTPS 证据服务。".into());
                }
            }
            if !text(config, "uploadAddr").is_empty() {
                upload_endpoint(config)?;
            }
            let host = text(config, "resourceHost");
            if host.len() > 253
                || host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
                || !matches!(url::Host::parse(host), Ok(url::Host::Domain(domain)) if domain.eq_ignore_ascii_case(host))
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
            {
                return Err("测试连接器需要配置精确的 HTTPS 素材主机名。".into());
            }
            Kind::Test
        }
        _ => return Err("未知 B1 连接器类型。".into()),
    };
    evidence_endpoint(config, kind)?;
    if evidence_mode(config, kind)? == EvidenceMode::Local {
        let fields: &[&str] = match kind {
            Kind::Test => &["taskUrl"],
            Kind::Production => &["verificationUrl"],
        };
        for field in fields {
            let url = endpoint(text(config, field), matches!(kind, Kind::Test))?;
            if matches!(kind, Kind::Production) && local_host(&url) {
                return Err("生产验收接口必须使用非回环 HTTPS 地址。".into());
            }
        }
    }
    let operators = config["operators"]
        .as_array()
        .ok_or("B1 连接器需要配置操作员名单。")?;
    if operators.is_empty()
        || operators.len() > 256
        || operators.iter().any(|operator| {
            !operator
                .as_str()
                .is_some_and(|name| safe_label(name, 256) && name.trim() == name)
        })
    {
        return Err("B1 操作员名单无效。".into());
    }
    // Ensure credentials can be opened on this machine, without using them.
    authorization_header(config, "header")?;
    Ok(())
}

fn authorization_header(
    config: &Value,
    field: &str,
) -> Result<Option<header::HeaderValue>, String> {
    if config.get(field).is_some_and(|value| !value.is_string()) {
        return Err("B1 连接器认证配置无效。".into());
    }
    let authorization = crate::secret_protect::unprotect_secret(text(config, field))?;
    if authorization.is_empty() {
        return Ok(None);
    }
    let mut value =
        header::HeaderValue::from_str(&authorization).map_err(|_| "B1 连接器认证配置无效。")?;
    value.set_sensitive(true);
    Ok(Some(value))
}

async fn response_json<T: DeserializeOwned>(mut response: reqwest::Response) -> Result<T, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "读取 B1 响应失败。")? {
        if bytes.len().saturating_add(chunk.len()) > MAX_JSON {
            return Err("B1 响应超过大小上限。".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "B1 响应格式不符合约定。".into())
}

async fn evidence<T: DeserializeOwned>(
    client: &Client,
    config: &Value,
    kind: Kind,
    body: &Value,
) -> Result<T, String> {
    let url = if evidence_mode(config, kind)? == EvidenceMode::Local {
        let field = match text(body, "operation") {
            "testPreflight" => "preflightUrl",
            "testStatus" => "taskUrl",
            "lookup" => "productionEvidenceUrl",
            "verify" => "verificationUrl",
            _ => return Err("未知 B1 查证操作。".into()),
        };
        let url = endpoint(text(config, field), matches!(kind, Kind::Test))?;
        if matches!(kind, Kind::Production) && local_host(&url) {
            return Err("生产查证接口必须使用非回环 HTTPS 地址。".into());
        }
        url
    } else { evidence_endpoint(config, kind)? };
    let mut request = client.post(url).json(body);
    if let Some(value) = authorization_header(config, "header")? {
        request = request.header(header::AUTHORIZATION, value);
    }
    let response = request.send().await.map_err(|_| "B1 证据服务请求失败。")?;
    if !response.status().is_success() {
        return Err("B1 证据服务未返回完整证据。".into());
    }
    response_json(response).await
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProductionEvidence {
    checked_at_ms: i64,
    evidence_revision: String,
    deployment_revision: String,
    source_sha256: String,
    target: String,
    task_id: String,
    supplier: String,
    update_scope: String,
    original: Value,
    retest: Value,
    gold: Vec<Value>,
    source_row_count: usize,
    excluded_row_count: usize,
    original_report_skipped: bool,
    no_prior_write: bool,
    no_in_flight: bool,
    no_newer_quote: bool,
    complete: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Draft {
    proof: String,
    request_id: String,
    payload: Value,
    target: String,
}

fn comparable_row(row: &Value, line: &str) -> Result<String, String> {
    let metadata_good = ["material", "specification", "factory", "warehouse"]
        .iter()
        .all(|key| row[key].as_str().is_some_and(|s| safe_label(s, 512)))
        && row["remark"]
            .as_str()
            .is_some_and(|s| s.len() <= 1024 && !s.chars().any(char::is_control));
    let valid_price = row["price"].as_f64().filter(|n| n.is_finite() && *n > 0.0);
    let row_line = row["productLine"]
        .as_u64()
        .map(|n| n.to_string())
        .or_else(|| row["productLine"].as_str().map(str::to_owned));
    if !metadata_good || valid_price.is_none() || row_line.as_deref() != Some(line) {
        return Err("复测或金标中的品线、价格、字段或备注核对不完整。".into());
    }
    Ok(json!([
        row["material"],
        row["specification"],
        valid_price,
        row["factory"],
        row["warehouse"],
        row["remark"]
    ])
    .to_string())
}

fn row_counts(rows: &[Value], line: &str) -> Result<BTreeMap<String, usize>, String> {
    let mut counts = BTreeMap::new();
    for row in rows {
        *counts.entry(comparable_row(row, line)?).or_insert(0) += 1;
    }
    Ok(counts)
}

fn draft(
    evidence: &ProductionEvidence,
    msg: &str,
    target: &Url,
    now: i64,
) -> Result<Draft, String> {
    if !evidence.complete
        || !evidence.original_report_skipped
        || !evidence.no_prior_write
        || !evidence.no_in_flight
        || !evidence.no_newer_quote
        || evidence.checked_at_ms > now
        || evidence.checked_at_ms < now.saturating_sub(EVIDENCE_AGE_MS)
        || evidence.target != target.as_str()
        || !identifier(&evidence.task_id)
        || !safe_label(&evidence.supplier, 128)
        || !safe_label(&evidence.update_scope, 256)
        || !safe_label(&evidence.evidence_revision, 128)
        || !safe_label(&evidence.deployment_revision, 128)
        || evidence.source_sha256.len() != 64
        || !evidence
            .source_sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err("查重、在途、更新范围、目标或证据时效未核实，单据只能查询。".into());
    }
    let dto = &evidence.original["nlpMsgDTO"];
    let original_meta = &evidence.original["recognitionMeta"];
    let rid = text(dto, "requestId");
    let line = dto["labels"]
        .as_u64()
        .or_else(|| dto["labels"].as_str()?.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .ok_or("原联系人品线未核实。")?
        .to_string();
    if dto["msgId"] != msg
        || !identifier(rid)
        || !safe_label(text(dto, "customerId"), 256)
        || !safe_label(text(dto, "corpId"), 256)
        || dto["channel"] != "product_line"
        || !(dto["industry"] == 4 || dto["industry"] == "4")
        || dto.to_string().contains("***")
        || original_meta["parserKind"] != "B1"
        || original_meta["status"] != "failed"
        || evidence.original["skuList"]
            .as_array()
            .is_none_or(|rows| !rows.is_empty())
    {
        return Err("原始记录不是已核实的工业材 B1 品线失败空回调。".into());
    }
    let retest = &evidence.retest;
    let meta = &retest["recognitionMeta"];
    let rows = retest["skuList"]
        .as_array()
        .filter(|rows| !rows.is_empty() && rows.len() <= 5000)
        .ok_or("缺少完整的复测行。")?;
    if retest["msgId"] != msg
        || retest["requestId"] != rid
        || meta["status"] != "completed"
        || meta["parserKind"] != "B1"
        || !meta["preparedText"].is_string()
        || !(meta["reason"].is_null() || meta["reason"] == "")
        || evidence.gold.len() != rows.len()
        || evidence
            .source_row_count
            .checked_sub(evidence.excluded_row_count)
            != Some(rows.len())
        || row_counts(rows, &line)? != row_counts(&evidence.gold, &line)?
    {
        return Err("复测结果、原件行数或逐行金标核对结果不一致。".into());
    }
    let payload = json!({"nlpMsgDTO":dto,"recognitionMeta":meta,"skuList":rows});
    let mut proof = serde_json::to_value(evidence).map_err(|_| "生产证据编码失败。")?;
    proof
        .as_object_mut()
        .expect("typed evidence object")
        .remove("checkedAtMs");
    Ok(Draft {
        proof: digest(&proof),
        request_id: rid.into(),
        payload,
        target: target.to_string(),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProductionStatus {
    message_id: String,
    request_id: String,
    report_accepted: Option<bool>,
    tx_msg_delivered: Option<bool>,
    matched: Option<bool>,
    written: Option<usize>,
    failed: Option<usize>,
    unique_products: Option<usize>,
    fields_matched: Option<bool>,
    pushed: Option<usize>,
}

fn status_flag(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "已核实",
        Some(false) => "未通过",
        None => "待核实",
    }
}

fn count(value: Option<usize>) -> String {
    value
        .map(|n| n.to_string())
        .unwrap_or_else(|| "待核实".into())
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApprovalDraft {
    request_id: String,
    evidence_fingerprint: String,
    payload_fingerprint: String,
    target: String,
}

impl From<&Draft> for ApprovalDraft {
    fn from(draft: &Draft) -> Self {
        Self {
            request_id: draft.request_id.clone(),
            evidence_fingerprint: draft.proof.clone(),
            payload_fingerprint: digest(&draft.payload),
            target: draft.target.clone(),
        }
    }
}

impl ApprovalDraft {
    fn matches(&self, draft: &Draft) -> bool {
        self.evidence_fingerprint == draft.proof
            && self.request_id == draft.request_id
            && self.target == draft.target
            && self.payload_fingerprint == digest(&draft.payload)
    }
}

fn start_preview(
    db: &Connection,
    inbound: &Inbound<'_>,
    message_id: &str,
    authorization: &str,
    now: i64,
) -> Result<(), String> {
    db.execute(
        "DELETE FROM im_b1_previews WHERE COALESCE(delivered,created) < ?1",
        [now.saturating_sub(APPROVAL_MS)],
    )
    .map_err(db_error)?;
    let changed = db
        .execute(
            "INSERT OR IGNORE INTO im_b1_previews(owner,origin,created,message_id,authorization)
         SELECT ?1, ?2, ?3, ?4, ?5 WHERE NOT EXISTS(SELECT 1 FROM im_b1_sends WHERE message_id=?4)",
            params![
                inbound.owner(),
                inbound.message_id,
                now,
                message_id,
                authorization
            ],
        )
        .map_err(db_error)?;
    if changed != 1 {
        return Err("该单已有发送记录，或当前会话已有一份预览，请先核查。".into());
    }
    Ok(())
}

fn confirmation_fingerprint(owner: &str, draft: &ApprovalDraft, confirmation: &str) -> String {
    digest(&json!([
        owner,
        draft.evidence_fingerprint,
        draft.payload_fingerprint,
        confirmation
    ]))
}

fn save_preview(
    db: &Connection,
    inbound: &Inbound<'_>,
    draft: &ApprovalDraft,
    confirmation: &str,
) -> Result<bool, String> {
    let owner = inbound.owner();
    let hash = confirmation_fingerprint(&owner, draft, confirmation);
    let draft = serde_json::to_string(draft).map_err(|_| "生产补偿预览编码失败。")?;
    Ok(db.execute("UPDATE im_b1_previews SET draft=?3, confirmation=?4 WHERE owner=?1 AND origin=?2 AND draft IS NULL",
        params![owner, inbound.message_id, draft, hash]).map_err(db_error)? == 1)
}

fn mark_delivery(
    db: &Connection,
    inbound: &Inbound<'_>,
    delivered: bool,
    now: i64,
) -> Result<(), String> {
    let owner = inbound.owner();
    if delivered {
        db.execute("UPDATE im_b1_previews SET delivered=?3 WHERE owner=?1 AND origin=?2 AND draft IS NOT NULL AND delivered IS NULL",
            params![owner, inbound.message_id, now]).map_err(db_error)?;
    } else {
        db.execute(
            "DELETE FROM im_b1_previews WHERE owner=?1 AND origin=?2",
            params![owner, inbound.message_id],
        )
        .map_err(db_error)?;
    }
    Ok(())
}

pub(crate) fn mark_preview_delivered(app: &AppHandle, inbound: &Inbound<'_>, delivered: bool) {
    let _ = with_db(app, |db| mark_delivery(db, inbound, delivered, now_ms()));
}

enum Pending {
    None,
    Duplicate,
    Cancelled,
    Approved {
        message_id: String,
        authorization: String,
        draft: ApprovalDraft,
        expires: i64,
    },
}

fn consume_message(
    db: &mut Connection,
    inbound: &Inbound<'_>,
    now: i64,
) -> Result<Pending, String> {
    let owner = inbound.owner();
    let tx = db.transaction().map_err(db_error)?;
    let record = tx.query_row(
        "SELECT origin,created,delivered,message_id,authorization,confirmation,draft FROM im_b1_previews WHERE owner=?1",
        [&owner], |r| Ok((r.get::<_,String>(0)?, r.get::<_,i64>(1)?, r.get::<_,Option<i64>>(2)?,
            r.get::<_,String>(3)?, r.get::<_,String>(4)?, r.get::<_,Option<String>>(5)?, r.get::<_,Option<String>>(6)?)),
    ).optional().map_err(db_error)?;
    let Some((origin, created, delivered, message_id, authorization, confirmation, raw)) = record
    else {
        return Ok(Pending::None);
    };
    if origin == inbound.message_id || inbound.arrived_ms < created {
        return Ok(Pending::Duplicate);
    }
    tx.execute("DELETE FROM im_b1_previews WHERE owner=?1", [&owner])
        .map_err(db_error)?;
    tx.commit().map_err(db_error)?;
    let (Some(delivered), Some(confirmation), Some(raw)) = (delivered, confirmation, raw) else {
        return Ok(Pending::Cancelled);
    };
    let expires = delivered.saturating_add(APPROVAL_MS);
    if !inbound.plain_private
        || inbound.previous_message_id != Some(origin.as_str())
        || inbound.arrived_ms <= delivered
        || inbound.arrived_ms > expires
        || now > expires
        || now < inbound.arrived_ms
        || !valid_confirmation(inbound.text)
    {
        return Ok(Pending::Cancelled);
    }
    let draft: ApprovalDraft =
        serde_json::from_str(&raw).map_err(|_| "已保存的生产预览不可用。")?;
    if confirmation_fingerprint(&owner, &draft, inbound.text) != confirmation {
        return Ok(Pending::Cancelled);
    }
    Ok(Pending::Approved {
        message_id,
        authorization,
        draft,
        expires,
    })
}

fn valid_confirmation(text: &str) -> bool {
    text.strip_prefix(CONFIRM_PREFIX).is_some_and(|code| {
        code.len() == 16
            && code
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
    })
}

fn reserve_send(
    db: &Connection,
    message_id: &str,
    draft: &ApprovalDraft,
    now: i64,
) -> Result<(), String> {
    // A successful statement must commit before the caller can reach the wire.
    if !db.is_autocommit() {
        return Err("无法持久化生产发送占位。".into());
    }
    let synchronous: i64 = db
        .pragma_query_value(None, "synchronous", |row| row.get(0))
        .map_err(db_error)?;
    if synchronous < 2 {
        db.pragma_update(None, "synchronous", 2).map_err(db_error)?;
    }
    let result = db.execute(
        "INSERT OR IGNORE INTO im_b1_sends(message_id,request_id,target,proof,attempted_at,state)
         VALUES (?1,?2,?3,?4,?5,'unknown')",
        params![
            message_id,
            draft.request_id,
            draft.target,
            draft.payload_fingerprint,
            now
        ],
    );
    if synchronous < 2 {
        db.pragma_update(None, "synchronous", synchronous)
            .map_err(db_error)?;
    }
    let inserted = result.map_err(db_error)?;
    if inserted != 1 {
        return Err("该单已占用生产发送记录，请使用补偿核查。".into());
    }
    Ok(())
}

#[derive(Deserialize)]
struct ReportData {
    #[serde(rename = "msgId", alias = "msg_id", alias = "messageId")]
    msg_id: Option<String>,
    #[serde(rename = "requestId", alias = "request_id")]
    request_id: Option<String>,
    #[serde(rename = "skuCount", alias = "sku_count")]
    sku_count: Option<usize>,
}

#[derive(Deserialize)]
struct ReportResponse {
    code: Value,
    success: bool,
    data: Option<ReportData>,
}

async fn post_once(
    client: &Client,
    target: Url,
    authorization: Option<header::HeaderValue>,
    message_id: &str,
    draft: &Draft,
) -> bool {
    let mut request = client.post(target).json(&draft.payload);
    if let Some(authorization) = authorization {
        request = request.header(header::AUTHORIZATION, authorization);
    }
    let Ok(response) = request.send().await else {
        return false;
    };
    if response.status() != StatusCode::OK {
        return false;
    }
    let Ok(body) = response_json::<ReportResponse>(response).await else {
        return false;
    };
    let rows = draft.payload["skuList"].as_array().map_or(0, Vec::len);
    body.success
        && (body.code == 0 || body.code == "0")
        && rows > 0
        && body.data.is_none_or(|data| {
            data.msg_id.is_none_or(|msg| msg == message_id)
                && data.request_id.is_none_or(|rid| rid == draft.request_id)
                && data.sku_count.is_none_or(|count| count == rows)
        })
}

async fn make_preview(
    app: &AppHandle,
    inbound: &Inbound<'_>,
    profile: &str,
    binding: u64,
    msg: &str,
) -> Result<String, String> {
    let authorization = with_db(app, |db| {
        authorize(db, inbound, profile, binding, Route::Production)
    })?;
    let target = report_endpoint(&authorization.config)?;
    let client = client()?;
    if authorization.write_allowed {
        with_db(app, |db| {
            start_preview(db, inbound, msg, &authorization.fingerprint, now_ms())
        })?;
    }
    let result = async {
        let evidence: ProductionEvidence = evidence(&client, &authorization.config, Kind::Production,
            &json!({"operation":"lookup","messageId":msg})).await?;
        let draft = draft(&evidence, msg, &target, now_ms())?;
        let sku_list = draft.payload["skuList"].as_array().ok_or("未取得复测行。")?;
        let (min, max) = sku_list.iter().filter_map(|row| row["price"].as_f64()).fold(
            (f64::INFINITY, f64::NEG_INFINITY), |(min, max), price| (min.min(price), max.max(price)),
        );
        let checked_at = chrono::DateTime::from_timestamp_millis(evidence.checked_at_ms)
            .and_then(|d| chrono::FixedOffset::east_opt(8 * 3600).map(|offset| d.with_timezone(&offset)))
            .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default();
        let mut details = format!("生产补偿预览 · 尚未回调\n原消息号 {msg}\n请求号 {}\n供应商 {}\n品线 {}\n更新范围 {}\n原件 {} 行、排除 {} 行、复测 {} 行\n核对字段匹配 {} / {} 行\n价格范围 {}–{}\n查证截止 {}（北京时间）\n证据版本 {}\n目标 {}",
            draft.request_id, evidence.supplier, draft.payload["nlpMsgDTO"]["labels"], evidence.update_scope,
            evidence.source_row_count, evidence.excluded_row_count, sku_list.len(), sku_list.len(), evidence.gold.len(),
            min, max, checked_at, evidence.evidence_revision, target,
        );
        let current = with_db(app, |db| authorize(db, inbound, profile, binding, Route::Production))?;
        if current.fingerprint != authorization.fingerprint {
            return Err("当前配置或会话已变化，请重新发起预览。".into());
        }
        if authorization.write_allowed {
            let confirmation = format!("{CONFIRM_PREFIX}{:016X}", rand::random::<u64>());
            with_db(app, |db| {
                let current = authorize(db, inbound, profile, binding, Route::Production)?;
                if current.fingerprint != authorization.fingerprint || !current.write_allowed
                    || !save_preview(db, inbound, &ApprovalDraft::from(&draft), &confirmation)? {
                    return Err("当前配置或会话已变化，请重新发起预览。".into());
                }
                Ok(())
            })?;
            details.push_str(&format!("\n请在五分钟内发送下一条独立消息\n{confirmation}"));
        } else {
            details.push_str("\n当前为只读预览。");
        }
        Ok(details)
    }.await;
    if authorization.write_allowed && result.is_err() {
        mark_preview_delivered(app, inbound, false);
    }
    result
}

// Tool calls may inspect a draft, but never create an IM confirmation token.
pub(crate) async fn agent_call(
    app: &AppHandle, inbound: &Inbound<'_>, profile: &str, binding: u64,
    name: &str, args: &Value,
) -> Result<String, String> {
    if !inbound.real_scope() || !inbound.plain_private {
        return Err("B1 工具仅支持已授权的私聊。".into());
    }
    match name {
        "b1_test" => {
            let command = text(args, "command");
            let expected = inbound.text.trim().strip_prefix("请").unwrap_or(inbound.text.trim()).trim();
            if command != expected { return Err("请用户明确发送完整的 B1联调 指令。".into()); }
            let raw = b1_parameter(command, "B1联调").ok_or("联调指令无效。")?;
            let parsed = TestCommand::parse(raw)?;
            let media = parsed.attachment_id().map(|id| referenced_attachment(inbound, id)).transpose()?;
            begin_test(app, inbound, profile, binding, parsed, media.as_ref())
        }
        "b1_status" | "b1_preview" | "b1_verify" => {
            let id = text(args, "id");
            if !identifier(id) || !inbound.text.contains(id) { return Err("请用户在当前消息中提供完整消息号或请求号。".into()); }
            match name {
                "b1_status" => test_status(app, inbound, profile, binding, id).await,
                "b1_verify" => verify_production(app, inbound, profile, binding, id).await,
                _ => {
                    let auth = with_db(app, |db| authorize(db, inbound, profile, binding, Route::Production))?;
                    let target = report_endpoint(&auth.config)?;
                    let proof: ProductionEvidence = evidence(&client()?, &auth.config, Kind::Production,
                        &json!({"operation":"lookup","messageId":id})).await?;
                    let draft = draft(&proof, id, &target, now_ms())?;
                    let current = with_db(app, |db| authorize(db, inbound, profile, binding, Route::Production))?;
                    if current.fingerprint != auth.fingerprint { return Err("生产方案已变化，请重新预览。".into()); }
                    Ok(format!("生产补偿只读预览 · {id}\n请求号 {}\n证据版本 {}\n报文 {}\n如需正式发送，请在私聊发送 补偿预览 {id}，再独立确认。", draft.request_id, proof.evidence_revision, draft.payload))
                }
            }
        }
        _ => Err("未知 B1 工具。".into()),
    }
}

async fn verify_production(
    app: &AppHandle,
    inbound: &Inbound<'_>,
    profile: &str,
    binding: u64,
    msg: &str,
) -> Result<String, String> {
    let (authorization, previous) = with_db(app, |db| {
        let authorization = authorize(db, inbound, profile, binding, Route::Production)?;
        let prior = db
            .query_row(
                "SELECT request_id,state FROM im_b1_sends WHERE message_id=?1",
                [msg],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(db_error)?;
        Ok((authorization, prior))
    })?;
    let client = client()?;
    let status: ProductionStatus = evidence(
        &client,
        &authorization.config,
        Kind::Production,
        &json!({"operation":"verify","messageId":msg,"requestId":previous.as_ref().map(|p| &p.0)}),
    )
    .await?;
    let current = with_db(app, |db| {
        authorize(db, inbound, profile, binding, Route::Production)
    })?;
    if current.fingerprint != authorization.fingerprint {
        return Err("当前生产方案已变化，请重新核查。".into());
    }
    if status.message_id != msg
        || !identifier(&status.request_id)
        || previous
            .as_ref()
            .is_some_and(|(rid, _)| *rid != status.request_id)
    {
        return Err("证据服务返回了其他单据，结果不可用。".into());
    }
    Ok(format!("生产补偿核查 · {msg}\n请求号 {}\n本机发送记录 {}\nReport 受理 {}\nTxMsg 投递 {}\nMatch 处理 {}\n写入成功 {} · 失败 {}\n独立商品数 {}\n字段核对 {}\n推送 {}",
        status.request_id, match previous.as_ref().map(|(_, state)| state.as_str()) {
            Some("accepted") => "Report 已受理", Some(_) => "待核实", None => "未占用发送记录",
        }, status_flag(status.report_accepted), status_flag(status.tx_msg_delivered), status_flag(status.matched),
        count(status.written), count(status.failed), count(status.unique_products), status_flag(status.fields_matched), count(status.pushed)))
}

async fn send_confirmed(
    app: &AppHandle,
    inbound: &Inbound<'_>,
    profile: &str,
    binding: u64,
    msg: &str,
    authorization: &str,
    approved: &ApprovalDraft,
    expires: i64,
) -> Result<String, String> {
    let resolved = with_db(app, |db| {
        authorize(db, inbound, profile, binding, Route::Production)
    })?;
    if resolved.fingerprint != authorization || !resolved.write_allowed {
        return Err("生产连接器、方案或技能版本已变更，请重新预览。".into());
    }
    let target = report_endpoint(&resolved.config)?;
    let client = client()?;
    let evidence: ProductionEvidence = evidence(
        &client,
        &resolved.config,
        Kind::Production,
        &json!({"operation":"lookup","messageId":msg,"requestId":approved.request_id}),
    )
    .await?;
    let latest = draft(&evidence, msg, &target, now_ms())?;
    if !approved.matches(&latest) {
        return Err("复查发现报文、原件、证据或生产目标变化，请重新预览。".into());
    }
    let report_authorization = with_db(app, |db| {
        let current = authorize(db, inbound, profile, binding, Route::Production)?;
        if current.fingerprint != authorization
            || !current.write_allowed
            || now_ms() > expires
            || crate::cancellation::is_cancelled(inbound.request_id)
        {
            return Err("确认已过期、取消或授权发生变化，请重新预览。".into());
        }
        let authorization = authorization_header(&current.config, "reportHeader")?;
        reserve_send(db, msg, approved, now_ms())?;
        Ok(authorization)
    })?;
    let accepted = post_once(&client, target, report_authorization, msg, &latest).await;
    if accepted {
        with_db(app, |db| {
            db.execute(
                "UPDATE im_b1_sends SET state='accepted' WHERE message_id=?1 AND state='unknown'",
                [msg],
            )
            .map_err(db_error)?;
            Ok(())
        })?;
        Ok(format!(
            "Report 已受理单据 {msg} · 请求号 {}\n请使用补偿核查确认写入和推送。",
            latest.request_id
        ))
    } else {
        Ok(format!(
            "单据 {msg} 的发送结果待核实 · 请求号 {}\n请使用补偿核查查看生产证据。",
            latest.request_id
        ))
    }
}

struct TestMaterial {
    biz: &'static str,
    kind: &'static str,
    url: Url,
}

fn test_business(name: &str) -> Result<&'static str, String> {
    match name {
        "工业材" => Ok("INDUSTRIAL"),
        "建材" => Ok("BUILDING"),
        _ => Err("请选择工业材或建材。".into()),
    }
}

fn material_url(raw_url: &str, config: &Value) -> Result<Url, String> {
    let allowed = text(config, "resourceHost");
    let url = Url::parse(raw_url).map_err(|_| "素材地址无效。")?;
    if raw_url.len() > 8192
        || url.scheme() != "https"
        || local_host(&url)
        || !matches!(url.host(), Some(url::Host::Domain(domain)) if domain.eq_ignore_ascii_case(allowed))
        || url.port_or_known_default() != Some(443)
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("素材须来自该测试连接器配置的 HTTPS 主机。".into());
    }
    Ok(url)
}

struct UploadEndpoint {
    url: Url,
    authorization: Option<header::HeaderValue>,
    tenant: Option<header::HeaderValue>,
}

fn upload_endpoint(config: &Value) -> Result<UploadEndpoint, String> {
    let mut origin = endpoint(text(config, "uploadAddr"), true)
        .map_err(|_| "请先配置隔离测试 Platform 上传地址。")?;
    if origin.path() != "/" {
        return Err("Platform 上传地址须为站点根地址。".into());
    }
    if origin.host_str() == Some("localhost.") {
        origin
            .set_host(Some("localhost"))
            .map_err(|_| "Platform 上传地址无效。")?;
    }
    let token = crate::secret_protect::unprotect_secret(text(config, "uploadHeader"))?;
    let token = token.trim();
    if (origin.scheme() != "https" && !token.is_empty())
        || (!local_host(&origin) && token.is_empty())
    {
        return Err("Platform 上传凭据须经 HTTPS 发送，远程上传需要已授权凭据。".into());
    }
    let authorization = if token.is_empty() {
        None
    } else {
        let bare = token.strip_prefix("Bearer ").unwrap_or(token);
        if bare.is_empty() || bare.chars().any(char::is_whitespace) {
            return Err("Platform 上传凭据格式无效。".into());
        }
        let mut header = header::HeaderValue::from_str(&format!("Bearer {bare}"))
            .map_err(|_| "Platform 上传凭据格式无效。")?;
        header.set_sensitive(true);
        Some(header)
    };
    let tenant = text(config, "uploadTenant");
    let tenant = if tenant.is_empty() {
        None
    } else {
        if tenant.len() > 64
            || !tenant
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err("Platform 租户标识无效。".into());
        }
        Some(header::HeaderValue::from_str(tenant).map_err(|_| "Platform 租户标识无效。")?)
    };
    let url = origin
        .join("admin-api/infra/file/upload")
        .map_err(|_| "Platform 上传地址无效。")?;
    Ok(UploadEndpoint {
        url,
        authorization,
        tenant,
    })
}

enum TestSource {
    Url(TestMaterial),
    Attachment {
        biz: &'static str,
        media: crate::wecom_proto::MediaRef,
        endpoint: UploadEndpoint,
    },
}

enum TestInput<'a> {
    Url { kind: &'static str, url: &'a str },
    Attachment(Option<&'a str>),
}

struct TestCommand<'a> {
    selector: Option<&'a str>,
    biz: &'static str,
    input: TestInput<'a>,
}

impl<'a> TestCommand<'a> {
    fn parse(raw: &'a str) -> Result<Self, String> {
        let (arguments, selector) = connectors::split_selector(raw)?;
        let fields = arguments.split_whitespace().collect::<Vec<_>>();
        let (biz, input) = match fields.as_slice() {
            &[biz, "上传附件"] => (biz, TestInput::Attachment(None)),
            &[biz, "上传附件", id] if safe_label(id, 256) => (biz, TestInput::Attachment(Some(id))),
            &[biz, kind, url] => {
                let kind = match kind {
                    "图片" => "IMAGE",
                    "文件" => "FILE",
                    _ => return Err("请选择图片或文件。".into()),
                };
                (biz, TestInput::Url { kind, url })
            }
            _ => return Err("格式：B1联调 <工业材|建材> <图片|文件> <HTTPS素材URL>，或 B1联调 <工业材|建材> 上传附件。可在末尾加 --connector <连接器标识>。".into()),
        };
        Ok(Self {
            selector,
            biz: test_business(biz)?,
            input,
        })
    }

    fn is_attachment(&self) -> bool {
        matches!(self.input, TestInput::Attachment(_))
    }

    fn attachment_id(&self) -> Option<&'a str> {
        match self.input { TestInput::Attachment(id) => id, _ => None }
    }

    fn source(
        self,
        config: &Value,
        attachment: Option<&crate::wecom_proto::MediaRef>,
    ) -> Result<TestSource, String> {
        match self.input {
            TestInput::Url { kind, url } => Ok(TestSource::Url(TestMaterial {
                biz: self.biz,
                kind,
                url: material_url(url, config)?,
            })),
            TestInput::Attachment(_) => {
                let endpoint = upload_endpoint(config)?;
                let media = attachment.ok_or("请在私聊指令中附上文件，或填写此前文件的消息 ID。")?;
                attachment_format(media)
                    .ok_or("联调附件仅支持 PNG、JPEG、WEBP、Excel、PDF、Word。")?;
                Ok(TestSource::Attachment {
                    biz: self.biz,
                    media: media.clone(),
                    endpoint,
                })
            }
        }
    }
}

fn attachment_format(media: &crate::wecom_proto::MediaRef) -> Option<(&'static str, &'static str)> {
    let extension = media
        .filename
        .as_deref()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension.to_ascii_lowercase());
    match (media.kind.as_str(), extension.as_deref()) {
        ("image", Some("png")) => Some(("IMAGE", "png")),
        ("image", Some("webp")) => Some(("IMAGE", "webp")),
        ("image", Some("jpg" | "jpeg")) => Some(("IMAGE", "jpg")),
        ("image", None) => Some(("IMAGE", "")),
        ("file", Some("xlsx")) => Some(("FILE", "xlsx")),
        ("file", Some("xls")) => Some(("FILE", "xls")),
        ("file", Some("pdf")) => Some(("FILE", "pdf")),
        ("file", Some("docx")) => Some(("FILE", "docx")),
        ("file", Some("doc")) => Some(("FILE", "doc")),
        _ => None,
    }
}

fn verified_extension(
    media: &crate::wecom_proto::MediaRef,
    bytes: &[u8],
) -> Option<(&'static str, &'static str)> {
    let (kind, extension) = attachment_format(media)?;
    let detected = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "jpg"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else if bytes.starts_with(b"%PDF-") {
        "pdf"
    } else if bytes.starts_with(b"PK\x03\x04") && matches!(extension, "xlsx" | "docx") {
        extension
    } else if bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1")
        && matches!(extension, "xls" | "doc")
    {
        extension
    } else {
        return None;
    };
    let valid = if kind == "IMAGE" {
        matches!(detected, "png" | "jpg" | "webp")
    } else {
        detected == extension
    };
    valid.then_some((kind, detected))
}

fn upload_body(mut bytes: Vec<u8>, extension: &str) -> (String, Vec<u8>) {
    let boundary = format!("workbench-b1-{:032x}", rand::random::<u128>());
    let filename = format!("{:032x}.{extension}", rand::random::<u128>());
    let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"path\"\r\n\r\nb1-e2e-test\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
    body.reserve(bytes.len() + boundary.len() + 8);
    body.append(&mut bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

async fn upload_once(
    client: &Client,
    endpoint: UploadEndpoint,
    bytes: Vec<u8>,
    extension: &str,
    config: &Value,
) -> Result<Url, String> {
    let (content_type, body) = upload_body(bytes, extension);
    let mut request = client
        .post(endpoint.url)
        .header(header::CONTENT_TYPE, content_type)
        .body(body);
    if let Some(authorization) = endpoint.authorization {
        request = request.header(header::AUTHORIZATION, authorization);
    }
    if let Some(tenant) = endpoint.tenant {
        request = request.header("tenant-id", tenant);
    }
    let response = request
        .send()
        .await
        .map_err(|_| "Platform 上传结果待核实。")?;
    if !response.status().is_success() {
        return Err("Platform 上传未受理。".into());
    }
    let body: Value = response_json(response).await?;
    if body["code"] != 0 {
        return Err("Platform 上传未返回成功结果。".into());
    }
    material_url(text(&body, "data"), config)
}

fn assistant_endpoint(config: &Value) -> Result<Url, String> {
    let raw = text(config, "addr").trim();
    let invalid = "请填写 Assistant 的 HTTP 或 HTTPS 根地址。";
    let (scheme, authority) = raw.split_once("://").unwrap_or(("https", raw));
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    if authority.is_empty()
        || authority.contains(['/', '?', '#', '@'])
        || authority.contains(char::from(92))
        || authority.chars().any(char::is_whitespace)
    {
        return Err(invalid.into());
    }
    let mut base = parse_endpoint(&format!("{scheme}://{authority}"))
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.path() == "/")
        .ok_or(invalid)?;
    if base.host_str() == Some("localhost.") {
        base.set_host(Some("localhost"))
            .map_err(|_| "Assistant 测试入口无效。")?;
    }
    let path = text(config, "recognizePath");
    let path = if path.is_empty() { "/api/steel/ai/recognize" } else { path };
    if !path.starts_with('/') || path.starts_with("//") || path.contains(['?', '#', '\\', '%'])
        || path.split('/').any(|part| part == "." || part == "..")
    {
        return Err("识别接口须为站点内的绝对路径。".into());
    }
    base.join(path)
        .map_err(|_| "Assistant 测试入口无效。".into())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestIsolation {
    request_id: String,
    checked_at_ms: i64,
    assistant_endpoint: String,
    resource_host: String,
    isolated_splitter: bool,
    isolated_nlp: bool,
    production_egress_blocked: bool,
    shared_queue_disabled: bool,
    assistant_force_refresh: bool,
    upload_endpoint: Option<String>,
    isolated_upload: Option<bool>,
    callback_url: Option<String>,
}

impl TestIsolation {
    fn remote_callback(&self, evidence_endpoint: &Url, request_id: &str) -> Option<Url> {
        let url = endpoint(self.callback_url.as_deref()?, false).ok()?;
        let (token, id) = url
            .path()
            .strip_prefix("/b1-test/callback/")?
            .split_once('/')?;
        (!local_host(&url)
            && url.origin() == evidence_endpoint.origin()
            && token.len() >= 32
            && identifier(token)
            && id == request_id)
            .then_some(url)
    }

    fn permits(
        &self,
        rid: &str,
        assistant: &Url,
        resource_host: &str,
        upload: Option<&Url>,
        now: i64,
    ) -> bool {
        self.request_id == rid
            && self.assistant_endpoint == assistant.as_str()
            && self.resource_host.eq_ignore_ascii_case(resource_host)
            && upload.is_none_or(|url| {
                self.isolated_upload == Some(true)
                    && self.upload_endpoint.as_deref() == Some(url.as_str())
            })
            && self.checked_at_ms <= now
            && self.checked_at_ms >= now.saturating_sub(EVIDENCE_AGE_MS)
            && self.isolated_splitter
            && self.isolated_nlp
            && self.production_egress_blocked
            && self.shared_queue_disabled
            && self.assistant_force_refresh
    }
}

#[derive(Clone)]
struct TestOwner {
    account_id: String,
    bot: String,
    session: String,
    user: String,
    message_id: String,
    request_id: String,
    profile: String,
    binding: u64,
}

impl TestOwner {
    fn new(msg: &Inbound<'_>, profile: &str, binding: u64) -> Self {
        Self {
            account_id: msg.account_id.into(),
            bot: msg.bot.into(),
            session: msg.session.into(),
            user: msg.user.into(),
            message_id: msg.message_id.into(),
            request_id: msg.request_id.into(),
            profile: profile.into(),
            binding,
        }
    }

    fn inbound(&self) -> Inbound<'_> {
        Inbound {
            account_id: &self.account_id,
            bot: &self.bot,
            session: &self.session,
            user: &self.user,
            message_id: &self.message_id,
            request_id: &self.request_id,
            text: "",
            plain_private: true,
            arrived_ms: 0,
            previous_message_id: None,
        }
    }
}

type TestJobs = HashMap<String, (String, tokio::sync::watch::Sender<bool>)>;

fn active_tests() -> &'static Mutex<TestJobs> {
    static ACTIVE: OnceLock<Mutex<TestJobs>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(HashMap::new()))
}

struct TestJob {
    owner: String,
    request: String,
}

impl TestJob {
    fn reserve(
        inbound: &Inbound<'_>,
        request: &str,
    ) -> Result<(Self, tokio::sync::watch::Receiver<bool>), String> {
        let owner = inbound.owner();
        let mut jobs = active_tests().lock().map_err(|_| "B1 联调队列不可用。")?;
        if jobs.contains_key(&owner) || jobs.len() >= 8 {
            return Err("该会话已有联调任务或本机已达并发上限。".into());
        }
        let (tx, rx) = tokio::sync::watch::channel(false);
        jobs.insert(owner.clone(), (request.into(), tx));
        Ok((
            Self {
                owner,
                request: request.into(),
            },
            rx,
        ))
    }
}

impl Drop for TestJob {
    fn drop(&mut self) {
        if let Ok(mut jobs) = active_tests().lock() {
            if jobs
                .get(&self.owner)
                .is_some_and(|(request, _)| request == &self.request)
            {
                jobs.remove(&self.owner);
            }
        }
    }
}

fn cancel_test(inbound: &Inbound<'_>) -> bool {
    if let Ok(jobs) = active_tests().lock() {
        if let Some((_, cancel)) = jobs.get(&inbound.owner()) {
            cancel.send_replace(true);
            return true;
        }
    }
    false
}

async fn wait_cancelled(cancel: &mut tokio::sync::watch::Receiver<bool>) {
    let _ = cancel.wait_for(|stopped| *stopped).await;
}

fn test_authorized(app: &AppHandle, owner: &TestOwner, expected: &Authorization) -> bool {
    with_db(app, |db| {
        authorize(
            db,
            &owner.inbound(),
            &owner.profile,
            owner.binding,
            Route::TestRun {
                connector_id: Some(&expected.connector_id),
                fingerprint: &expected.fingerprint,
            },
        )
    })
    .is_ok_and(|auth| auth.write_allowed)
}

fn begin_test(
    app: &AppHandle,
    inbound: &Inbound<'_>,
    profile: &str,
    binding: u64,
    command: TestCommand<'_>,
    attachment: Option<&crate::wecom_proto::MediaRef>,
) -> Result<String, String> {
    let authorization = with_db(app, |db| {
        authorize(
            db,
            inbound,
            profile,
            binding,
            Route::TestSubmit {
                selector: command.selector,
                upload: command.is_attachment(),
            },
        )
    })?;
    let assistant = assistant_endpoint(&authorization.config)?;
    let material = command.source(&authorization.config, attachment)?;
    let client = client()?;
    let request = format!("{:032x}", rand::random::<u128>());
    let (job, cancel) = TestJob::reserve(inbound, &request)?;
    let resource = match &material {
        TestSource::Url(material) => {
            let mut url = material.url.clone();
            url.set_query(None);
            url.to_string()
        }
        TestSource::Attachment { .. } => {
            format!("attachment:{}/{}", inbound.owner(), inbound.message_id)
        }
    };
    // An uncertain receipt locks that material in the same test environment. It can
    // be reconciled using the original request ID and the evidence service.
    let source = test_resource_key(&assistant, &resource);
    let replay = with_db(app, |db| {
        register_test(db, inbound, &authorization, &request, &source)
    })?;
    if let Some(replay) = replay {
        return Ok(format!(
            "该消息已登记 · 请求号 {replay}\n可发送 B1联调状态 {replay}"
        ));
    }
    let app = app.clone();
    let owner = TestOwner::new(inbound, profile, binding);
    let worker_request = request.clone();
    tokio::spawn(async move {
        let _job = job;
        run_test(
            &app,
            &worker_request,
            owner,
            authorization,
            client,
            assistant,
            material,
            cancel,
        )
        .await;
    });
    Ok(format!("B1 隔离联调已登记 · 请求号 {request}\n可发送 B1联调状态 {request} 查询回执、回调和核对结果。"))
}

fn register_test(
    db: &Connection,
    inbound: &Inbound<'_>,
    authorization: &Authorization,
    request: &str,
    source: &str,
) -> Result<Option<String>, String> {
    let owner = inbound.owner();
    let replay = db
        .query_row(
            "SELECT request_id FROM im_b1_test_runs WHERE owner=?1 AND inbound_id=?2",
            params![owner, inbound.message_id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(db_error)?;
    if replay.is_some() {
        return Ok(replay);
    }
    let inserted = db.execute(
        "INSERT OR IGNORE INTO im_b1_test_runs(request_id,owner,authorization,inbound_id,resource,created,state,connector_id)
         SELECT ?1,?2,?3,?4,?5,?6,'preparing',?7 WHERE NOT EXISTS(
         SELECT 1 FROM im_b1_test_runs WHERE resource=?5 AND state IN ('preparing','submitting','accepted','pending','unknown','cancelled_unknown','callback_received','conflicting_callbacks','upload_unknown'))",
        params![request, owner, authorization.fingerprint, inbound.message_id, source, now_ms(), authorization.connector_id],
    ).map_err(db_error)?;
    if inserted != 1 {
        return Err("相同素材在该测试环境仍有未核实任务，请先按原请求号核查。".into());
    }
    Ok(None)
}

fn test_resource_key(assistant: &Url, resource: &str) -> String {
    digest(&json!([assistant.as_str(), resource]))
}

fn update_test_resource(db: &Connection, rid: &str, resource: &str) -> Result<bool, String> {
    Ok(db.execute(
        "UPDATE im_b1_test_runs SET resource=?2 WHERE request_id=?1 AND state='preparing'
         AND NOT EXISTS (SELECT 1 FROM im_b1_test_runs WHERE request_id!=?1 AND resource=?2
                        AND state IN ('preparing','submitting','accepted','pending','unknown','cancelled_unknown','callback_received','conflicting_callbacks','upload_unknown'))",
        params![rid, resource],
    ).map_err(db_error)? == 1)
}

#[derive(Default)]
struct CallbackSummary {
    count: usize,
    rows: Option<usize>,
    fingerprint: Option<String>,
    conflicting: bool,
}

impl CallbackSummary {
    fn register(&mut self, payload: &Value) {
        self.count += 1;
        let fingerprint = digest(payload);
        if self
            .fingerprint
            .as_ref()
            .is_some_and(|previous| previous != &fingerprint)
        {
            self.conflicting = true;
        } else if self.fingerprint.is_none() {
            self.rows = payload["skuList"].as_array().map(Vec::len);
            self.fingerprint = Some(fingerprint);
        }
    }
}

async fn read_callback(stream: &mut TcpStream, path: &str, request_id: &str) -> Option<Value> {
    let mut data = Vec::with_capacity(2048);
    let mut buffer = [0; 2048];
    let body_start = loop {
        let size = stream.read(&mut buffer).await.ok()?;
        if size == 0 {
            return None;
        }
        data.extend_from_slice(&buffer[..size]);
        if let Some(end) = data.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            if end > 8192 {
                return None;
            }
            break end + 4;
        }
        if data.len() > 8192 {
            return None;
        }
    };
    let mut lines = std::str::from_utf8(&data[..body_start - 4])
        .ok()?
        .split("\r\n");
    let request_line = lines.next()?;
    if request_line != format!("POST {path} HTTP/1.1")
        && request_line != format!("POST {path} HTTP/1.0")
    {
        return None;
    }
    let mut length = None;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return None;
        }
        if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() {
                return None;
            }
            length = value.trim().parse::<usize>().ok();
            if length.is_none() {
                return None;
            }
        }
    }
    let length = length.filter(|length| *length > 0 && *length <= MAX_JSON)?;
    let end = body_start + length;
    if data.len() > end {
        return None;
    }
    if data.len() < end {
        let already_read = data.len();
        data.resize(end, 0);
        stream.read_exact(&mut data[already_read..]).await.ok()?;
    }
    let value: Value = serde_json::from_slice(&data[body_start..]).ok()?;
    let dto = &value["nlpMsgDTO"];
    if dto["msgId"] != request_id
        || dto
            .get("requestId")
            .is_some_and(|value| value != request_id)
        || !value["skuList"].is_array()
    {
        return None;
    }
    Some(value)
}

async fn callback_listener(
    listener: TcpListener,
    path: String,
    request: String,
    sender: tokio::sync::mpsc::Sender<Value>,
) {
    while let Ok((mut stream, _)) = listener.accept().await {
        let parsed = tokio::time::timeout(
            Duration::from_secs(3),
            read_callback(&mut stream, &path, &request),
        )
        .await;
        if let Ok(Some(payload)) = parsed {
            let Ok(()) = sender.try_send(payload) else {
                continue;
            };
            let body = br#"{"ucode":200}"#;
            let header = format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len());
            let _ = tokio::time::timeout(Duration::from_secs(2), async {
                stream.write_all(header.as_bytes()).await?;
                stream.write_all(body).await
            })
            .await;
        } else {
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                stream.write_all(
                    b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                ),
            )
            .await;
        }
    }
}

struct CallbackGuard(tokio::task::JoinHandle<()>);
impl Drop for CallbackGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn local_test_callback(
    rid: &str,
) -> std::io::Result<(String, CallbackGuard, tokio::sync::mpsc::Receiver<Value>)> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let addr = listener.local_addr()?;
    let nonce = rand::random::<u128>();
    let path = format!("/b1-test/callback/{nonce:032x}/{rid}");
    let callback_url = format!("http://{addr}{path}");
    let (send, receive) = tokio::sync::mpsc::channel(8);
    let guard = CallbackGuard(tokio::spawn(callback_listener(
        listener,
        path,
        rid.into(),
        send,
    )));
    Ok((callback_url, guard, receive))
}

fn test_submission(rid: &str, material: &TestMaterial, callback_url: &str) -> Value {
    let mut request = json!({"requestId":rid,"bizType":material.biz,"inputType":material.kind,
        "content":material.url.as_str(),"async":true,"callbackUrl":callback_url,
        "callbackContext":{"msgId":rid,"requestId":rid,"source":"steel-b1-e2e-test"}});
    if material.biz == "INDUSTRIAL" {
        request["msgId"] = json!(rid);
        request["parserKind"] = json!("B1");
        request["forceRefresh"] = json!(true);
        request["inputPrepared"] = json!(false);
    }
    request
}

fn write_test_state(
    app: &AppHandle,
    request: &str,
    state: &str,
    task: Option<&str>,
    callbacks: &CallbackSummary,
) -> Result<(), String> {
    with_db(app, |db| {
        db.execute("UPDATE im_b1_test_runs SET state=?2,task_id=coalesce(?3,task_id),callbacks=?4,row_count=?5,callback_digest=?6 WHERE request_id=?1",
            params![request,state,task,callbacks.count,callbacks.rows,callbacks.fingerprint]).map_err(db_error)?;
        Ok(())
    })
}

async fn submit_test(client: &Client, assistant: Url, request: &Value) -> Option<String> {
    let response = client.post(assistant).json(request).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body: Value = response_json(response).await.ok()?;
    // Assistant forwards the NLP acceptance state verbatim.  Industrial B1
    // currently returns `processing` (and older deployments may return
    // `accepted`/`queued` or an upper-case `ACCEPTED`), all of which mean the
    // request was accepted and should be tracked by requestId/taskId.
    let status = text(&body["data"], "status");
    let accepted = [
        "submitted", "pending", "running", "processing", "accepted", "queued",
    ]
    .iter()
    .any(|candidate| status.eq_ignore_ascii_case(candidate));
    if body["success"] != true || !accepted {
        return None;
    }
    let task = &body["data"]["taskId"];
    let task = task
        .as_str()
        .map(str::to_owned)
        .or_else(|| task.as_u64().map(|n| n.to_string()))?;
    identifier(&task).then_some(task)
}

async fn run_test(
    app: &AppHandle,
    rid: &str,
    owner: TestOwner,
    authorization: Authorization,
    client: Client,
    assistant: Url,
    material: TestSource,
    mut cancel: tokio::sync::watch::Receiver<bool>,
) {
    let mut summary = CallbackSummary::default();
    let failed_before_submit =
        || write_test_state(app, rid, "not_submitted", None, &CallbackSummary::default());
    if *cancel.borrow() || !test_authorized(app, &owner, &authorization) {
        let _ = failed_before_submit();
        return;
    }
    let resource_host = text(&authorization.config, "resourceHost");
    let upload = match &material {
        TestSource::Url(_) => None,
        TestSource::Attachment { endpoint, .. } => Some(endpoint.url.clone()),
    };
    let mut isolation_request = json!({"operation":"testPreflight","requestId":rid,"assistantEndpoint":assistant.as_str(),
        "resourceHost":resource_host});
    let remote = !local_host(&assistant);
    if remote {
        isolation_request["remoteCallback"] = json!(true);
    }
    if let Some(url) = &upload {
        isolation_request["uploadEndpoint"] = json!(url.as_str());
    }
    let isolation = tokio::select! {
        biased;
        _ = wait_cancelled(&mut cancel) => { let _ = failed_before_submit(); return; }
        result = evidence::<TestIsolation>(&client, &authorization.config, Kind::Test, &isolation_request) => result,
    };
    let Ok(isolation) = isolation else {
        let _ = write_test_state(app, rid, "isolation_unverified", None, &summary);
        return;
    };
    if !isolation.permits(rid, &assistant, resource_host, upload.as_ref(), now_ms()) {
        let _ = write_test_state(app, rid, "isolation_unverified", None, &summary);
        return;
    }
    let remote_callback = if remote {
        let callback = evidence_endpoint(&authorization.config, Kind::Test)
            .ok()
            .and_then(|url| isolation.remote_callback(&url, rid));
        let Some(callback) = callback else {
            let _ = write_test_state(app, rid, "remote_callback_unverified", None, &summary);
            return;
        };
        Some(callback)
    } else {
        None
    };
    let material = match material {
        TestSource::Url(material) => material,
        TestSource::Attachment {
            biz,
            media,
            endpoint,
        } => {
            if !test_authorized(app, &owner, &authorization) {
                let _ = failed_before_submit();
                return;
            }
            let download = tokio::select! {
                biased;
                _ = wait_cancelled(&mut cancel) => { let _ = failed_before_submit(); return; }
                result = tokio::time::timeout(Duration::from_secs(30), crate::wecom_media::fetch_inbound_bytes(app, &owner.bot, &media)) => result,
            };
            let Ok(Ok((bytes, _))) = download else {
                let _ = write_test_state(app, rid, "attachment_unavailable", None, &summary);
                return;
            };
            let Some((kind, extension)) = (bytes.len() <= MAX_UPLOAD)
                .then(|| verified_extension(&media, &bytes))
                .flatten()
            else {
                let _ = write_test_state(app, rid, "attachment_unavailable", None, &summary);
                return;
            };
            let sha = format!("{:x}", Sha256::digest(&bytes));
            let source = test_resource_key(&assistant, &format!("sha256:{sha}"));
            if !with_db(app, |db| update_test_resource(db, rid, &source)).unwrap_or(false) {
                let _ = write_test_state(app, rid, "material_already_in_flight", None, &summary);
                return;
            }
            if !test_authorized(app, &owner, &authorization)
                || !isolation.permits(
                    rid,
                    &assistant,
                    resource_host,
                    Some(&endpoint.url),
                    now_ms(),
                )
            {
                let _ = failed_before_submit();
                return;
            }
            let upload = tokio::select! {
                biased;
                _ = wait_cancelled(&mut cancel) => { let _ = write_test_state(app, rid, "upload_unknown", None, &summary); return; }
                result = upload_once(&client, endpoint, bytes, extension, &authorization.config) => result,
            };
            let Ok(url) = upload else {
                let _ = write_test_state(app, rid, "upload_unknown", None, &summary);
                return;
            };
            TestMaterial { biz, kind, url }
        }
    };
    let (body, local_callback) = if let Some(url) = remote_callback {
        (test_submission(rid, &material, url.as_str()), None)
    } else {
        let Ok((url, listener, receiver)) = local_test_callback(rid).await else {
            let _ = failed_before_submit();
            return;
        };
        (
            test_submission(rid, &material, &url),
            Some((listener, receiver)),
        )
    };
    if *cancel.borrow()
        || !test_authorized(app, &owner, &authorization)
        || !isolation.permits(rid, &assistant, resource_host, upload.as_ref(), now_ms())
    {
        let _ = failed_before_submit();
        return;
    }
    if write_test_state(app, rid, "submitting", None, &summary).is_err() {
        return;
    }
    let receipt = tokio::select! {
        biased;
        _ = wait_cancelled(&mut cancel) => {
            let _ = write_test_state(app, rid, "cancelled_unknown", None, &summary);
            return;
        }
        receipt = submit_test(&client, assistant, &body) => receipt,
    };
    let task = receipt.as_deref();
    let mut state = if task.is_some() {
        "accepted"
    } else {
        "unknown"
    };
    if write_test_state(app, rid, state, task, &summary).is_err() {
        return;
    }
    let Some((_listener, mut receive)) = local_callback else {
        return;
    };
    let mut deadline = Box::pin(tokio::time::sleep(Duration::from_secs(120)));
    let mut recheck = tokio::time::interval(Duration::from_secs(3));
    loop {
        tokio::select! {
            biased;
            _ = wait_cancelled(&mut cancel) => { state = "cancelled_unknown"; break; }
            _ = recheck.tick() => {
                if !test_authorized(app, &owner, &authorization) { state = "cancelled_unknown"; break; }
            }
            item = receive.recv() => {
                let Some(payload) = item else { break; };
                summary.register(&payload);
                if summary.conflicting { state = "conflicting_callbacks"; break; }
                state = "callback_received";
                if write_test_state(app, rid, state, task, &summary).is_err() { return; }
                if summary.count == 1 { deadline.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(8)); }
                if summary.count >= 8 { break; }
            }
            _ = &mut deadline => { if state == "accepted" { state = "pending"; } break; }
        }
    }
    let _ = write_test_state(app, rid, state, task, &summary);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestEvidence {
    request_id: String,
    checked_at_ms: i64,
    ocr_fresh: Option<bool>,
    nlp_fresh: Option<bool>,
    terminal: bool,
    parent_status: String,
    callback_sha256: Option<String>,
    expected_rows: Option<usize>,
    matched_rows: Option<usize>,
}

impl TestEvidence {
    fn is_terminal(&self) -> bool {
        self.terminal
            && matches!(
                self.parent_status.as_str(),
                "completed" | "failed" | "filtered" | "timeout" | "partial_failed"
            )
    }

    fn callback_verified(&self, run: &TestRun, remote: bool) -> bool {
        if remote {
            // For remote deployments the configured evidence service receives the callback.
            return self.callback_sha256.as_ref().is_some_and(|hash| {
                hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
            });
        }
        run.sha.is_some() && run.sha == self.callback_sha256 && run.state != "conflicting_callbacks"
    }
}

struct TestRun {
    connector_id: Option<String>,
    fingerprint: String,
    state: String,
    task: Option<String>,
    callbacks: usize,
    rows: Option<usize>,
    sha: Option<String>,
}

impl TestRun {
    fn route(&self) -> Route<'_> {
        Route::TestRun {
            connector_id: self.connector_id.as_deref(),
            fingerprint: &self.fingerprint,
        }
    }
}

fn load_test_run(db: &Connection, inbound: &Inbound<'_>, rid: &str) -> Result<TestRun, String> {
    db.query_row(
        "SELECT connector_id,authorization,state,task_id,callbacks,row_count,callback_digest
         FROM im_b1_test_runs WHERE request_id=?1 AND owner=?2",
        params![rid, inbound.owner()],
        |r| {
            Ok(TestRun {
                connector_id: r.get(0)?,
                fingerprint: r.get(1)?,
                state: r.get(2)?,
                task: r.get(3)?,
                callbacks: r.get(4)?,
                rows: r.get(5)?,
                sha: r.get(6)?,
            })
        },
    )
    .optional()
    .map_err(db_error)?
    .ok_or_else(|| "当前会话找不到该联调任务。".into())
}

fn reconcile_test_run(
    db: &Connection,
    inbound: &Inbound<'_>,
    rid: &str,
    authorization: &Authorization,
    evidence: &TestEvidence,
) -> Result<bool, String> {
    if evidence.request_id != rid || !evidence.is_terminal() {
        return Ok(false);
    }
    let owner = inbound.owner();
    let jobs = active_tests().lock().map_err(|_| "B1 联调队列不可用。")?;
    // The worker can still record a receipt or a conflicting callback. Only
    // release the material after it exits, including after a process restart.
    if jobs.get(&owner).is_some_and(|(id, _)| id == rid) {
        return Ok(false);
    }
    db.execute(
        "UPDATE im_b1_test_runs SET state='evidence_complete'
         WHERE request_id=?1 AND owner=?2 AND authorization=?3
           AND (connector_id IS NULL OR connector_id=?4)
           AND state IN ('submitting','accepted','pending','unknown','cancelled_unknown','callback_received')",
        params![rid, owner, authorization.fingerprint, authorization.connector_id],
    )
    .map(|changed| changed == 1)
    .map_err(db_error)
}

async fn test_status(
    app: &AppHandle,
    inbound: &Inbound<'_>,
    profile: &str,
    binding: u64,
    rid: &str,
) -> Result<String, String> {
    let (run, authorization) = with_db(app, |db| {
        let run = load_test_run(db, inbound, rid)?;
        let authorization = authorize(db, inbound, profile, binding, run.route())?;
        Ok((run, authorization))
    })?;
    let remote = !local_host(&assistant_endpoint(&authorization.config)?);
    let label = match run.state.as_str() {
        "preparing" => "准备中",
        "submitting" => "提交中",
        "accepted" => "已受理",
        "not_submitted" => "未提交",
        "isolation_unverified" => "未核实隔离出口及强刷配置，未提交",
        "remote_callback_unverified" => "测试证据服务未提供可用的 HTTPS 回调地址，未提交",
        "attachment_unavailable" => "附件下载失败、超限或格式不符，未提交",
        "material_already_in_flight" => "相同附件已有未核实运行，未提交",
        "upload_unknown" => "上传结果待核实，未提交识别任务",
        "pending" => "已受理，回调待核实",
        "callback_received" => "收到回调",
        "conflicting_callbacks" => "回调存在冲突",
        "cancelled_unknown" => "已停止等待，提交结果待核实",
        "evidence_complete" => "有终态证据",
        _ => "提交结果待核实",
    };
    let mut summary = format!(
        "B1 隔离联调 · {rid}\n状态 {label}\n任务号 {}",
        run.task.as_deref().unwrap_or("待核实")
    );
    if !remote {
        summary.push_str(&format!(
            "\n回调 {} 次 · 行数 {}",
            run.callbacks,
            count(run.rows)
        ));
    }
    if matches!(
        run.state.as_str(),
        "preparing"
            | "not_submitted"
            | "isolation_unverified"
            | "remote_callback_unverified"
            | "attachment_unavailable"
            | "material_already_in_flight"
            | "upload_unknown"
    ) {
        return Ok(summary);
    }
    let client = client()?;
    let evidence: TestEvidence = evidence(
        &client,
        &authorization.config,
        Kind::Test,
        &json!({"operation":"testStatus","requestId":rid}),
    )
    .await?;
    let now = now_ms();
    if evidence.request_id != rid
        || !matches!(
            evidence.parent_status.as_str(),
            "submitted"
                | "running"
                | "completed"
                | "failed"
                | "filtered"
                | "timeout"
                | "partial_failed"
        )
        || evidence.checked_at_ms > now
        || evidence.checked_at_ms < now.saturating_sub(EVIDENCE_AGE_MS)
    {
        return Err("测试证据未对应本轮请求或已过期。".into());
    }
    let valid_count = evidence
        .matched_rows
        .zip(evidence.expected_rows)
        .filter(|(matched, expected)| matched <= expected);
    let callback_verified = evidence.callback_verified(&run, remote);
    if remote {
        summary.push_str(if callback_verified {
            "\n回调 证据服务已收到"
        } else {
            "\n回调 待核实"
        });
    }
    let compare = match valid_count {
        Some((matched, expected)) if callback_verified => format!("{matched}/{expected} 行"),
        _ => "待核实".into(),
    };
    summary.push_str(&format!(
        "\n父任务 {}\nOCR 刷新 {}\nNLP 刷新 {}\n原件核对 {compare}",
        evidence.parent_status,
        status_flag(evidence.ocr_fresh),
        status_flag(evidence.nlp_fresh)
    ));
    let reconciled = with_db(app, |db| {
        authorize(
            db,
            inbound,
            profile,
            binding,
            Route::TestRun {
                connector_id: Some(&authorization.connector_id),
                fingerprint: &authorization.fingerprint,
            },
        )?;
        reconcile_test_run(db, inbound, rid, &authorization, &evidence)
    })?;
    if reconciled {
        summary.push_str("\n已按终态证据解除素材占位。");
    }
    Ok(summary)
}

fn b1_parameter<'a>(input: &'a str, command: &str) -> Option<&'a str> {
    input
        .strip_prefix(command)?
        .strip_prefix(char::is_whitespace)
        .map(str::trim)
}

// Only admitted private messages reach this store with an attachment. Keep platform
// media references in memory; never accept a URL or file path supplied by the model.
fn attachment_store() -> &'static Mutex<HashMap<(String, String), (Instant, crate::wecom_proto::MediaRef)>> {
    static STORE: OnceLock<Mutex<HashMap<(String, String), (Instant, crate::wecom_proto::MediaRef)>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remember_attachment(inbound: &Inbound<'_>, media: &crate::wecom_proto::MediaRef) {
    if attachment_format(media).is_none() { return; }
    if let Ok(mut store) = attachment_store().lock() {
        let now = Instant::now();
        store.retain(|_, (at, _)| now.duration_since(*at) < Duration::from_secs(300));
        if store.len() >= 256 {
            if let Some(oldest) = store.iter().min_by_key(|(_, (at, _))| *at).map(|(key, _)| key.clone()) {
                store.remove(&oldest);
            }
        }
        store.insert((inbound.owner(), inbound.message_id.to_owned()), (now, media.clone()));
    }
}

fn referenced_attachment(inbound: &Inbound<'_>, id: &str) -> Result<crate::wecom_proto::MediaRef, String> {
    let store = attachment_store().lock().map_err(|_| "附件缓存不可用，请重新发送。")?;
    store.get(&(inbound.owner(), id.to_owned()))
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(300))
        .map(|(_, media)| media.clone())
        .ok_or_else(|| "附件已过期或不属于当前私聊，请重新发送。".into())
}

pub(crate) async fn dispatch(
    app: &AppHandle,
    inbound: Inbound<'_>,
    profile_id: &str,
    binding_revision: u64,
    attachment: Option<&crate::wecom_proto::MediaRef>,
) -> Option<String> {
    if !inbound.real_scope() {
        return None;
    }
    if let Some(media) = attachment { remember_attachment(&inbound, media); }
    let input = inbound.text.trim();
    let is_confirmation = input.starts_with(CONFIRM_PREFIX) || input == "确认执行补偿";
    let command = ["补偿预览", "补偿核查", "B1联调状态", "B1联调"]
        .into_iter()
        .find_map(|command| {
            if input == command {
                Some((command, ""))
            } else {
                b1_parameter(input, command).map(|args| (command, args))
            }
        });
    let pending = with_db(app, |db| consume_message(db, &inbound, now_ms()));
    let mut prefix = None;
    match pending {
        Ok(Pending::Approved {
            message_id,
            authorization,
            draft,
            expires,
        }) => {
            let _cancel = crate::cancellation::CancelGuard::new(inbound.request_id);
            return Some(
                send_confirmed(
                    app,
                    &inbound,
                    profile_id,
                    binding_revision,
                    &message_id,
                    &authorization,
                    &draft,
                    expires,
                )
                .await
                .unwrap_or_else(|e| e),
            );
        }
        Ok(Pending::Cancelled) => prefix = Some("上次生产预览已作废。"),
        Ok(Pending::Duplicate) if command.is_some() || is_confirmation => {
            return Some("该生产预览消息已处理。".into())
        }
        Err(error) if command.is_some() || is_confirmation => return Some(error),
        _ => {}
    }
    if is_confirmation {
        return Some(prefix.unwrap_or("当前会话没有可确认的生产预览。").into());
    }
    if input == "停止" && cancel_test(&inbound) {
        return Some("已停止等待 B1 联调，请按原请求号核查任务。".into());
    }
    let Some((command, args)) = command else {
        return prefix.map(str::to_owned);
    };
    if !inbound.plain_private && attachment.is_none() {
        return Some(
            "请在已授权的私聊发送独立的 B1 指令。上传附件使用 B1联调 <工业材|建材> 上传附件。"
                .into(),
        );
    }
    let test_command = (command == "B1联调").then(|| TestCommand::parse(args));
    let referenced = match test_command.as_ref().and_then(|c| c.as_ref().ok()).and_then(|c| c.attachment_id()) {
        Some(_) if attachment.is_some() => return Some("请只选择当前附件或此前的附件消息 ID。".into()),
        Some(id) => match referenced_attachment(&inbound, id) {
            Ok(media) => Some(media),
            Err(error) => return Some(error),
        },
        None => None,
    };
    let result = match (command, test_command) {
        (_, Some(Err(error))) => Err(error),
        (_, command)
            if attachment.is_some()
                && !matches!(command, Some(Ok(ref command)) if command.is_attachment()) =>
        {
            Err("上传附件使用 B1联调 <工业材|建材> 上传附件。".into())
        }
        ("补偿预览", _) if identifier(args) => {
            make_preview(app, &inbound, profile_id, binding_revision, args).await
        }
        ("补偿核查", _) if identifier(args) => {
            verify_production(app, &inbound, profile_id, binding_revision, args).await
        }
        ("B1联调状态", _) if identifier(args) => {
            test_status(app, &inbound, profile_id, binding_revision, args).await
        }
        (_, Some(Ok(command))) => begin_test(
            app,
            &inbound,
            profile_id,
            binding_revision,
            command,
            attachment.or(referenced.as_ref()),
        ),
        _ => Err(format!("请输入 {command} 和一个完整的消息号或请求号。")),
    };
    let body = result.unwrap_or_else(|e| e);
    Some(prefix.map_or_else(|| body.clone(), |prefix| format!("{prefix}\n{body}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "确认执行补偿 A1B2C3D4E5F60789";
    const CREATED: i64 = 1_000;
    const DELIVERED: i64 = 2_000;

    fn inbound<'a>(id: &'a str, text: &'a str, at: i64) -> Inbound<'a> {
        Inbound {
            account_id: "configured-account",
            bot: "robot-running-session",
            session: "private-chat",
            user: "operator",
            message_id: id,
            request_id: "host-turn",
            text,
            plain_private: true,
            arrived_ms: at,
            previous_message_id: Some("preview-msg-id"),
        }
    }

    fn db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        schema(&db).unwrap();
        db
    }

    #[test]
    fn automatic_evidence_mode_prefers_shared_service_and_supports_legacy_local_pair() {
        let shared = json!({"evidenceMode":"auto","evidenceUrl":"https://evidence.example.invalid/b1",
            "preflightUrl":"http://127.0.0.1:8080/preflight","taskUrl":"http://127.0.0.1:8080/task"});
        assert_eq!(evidence_mode(&shared, Kind::Test), Ok(EvidenceMode::External));

        let local = json!({"evidenceMode":"auto",
            "preflightUrl":"http://127.0.0.1:8080/preflight","taskUrl":"http://127.0.0.1:8080/task"});
        assert_eq!(evidence_mode(&local, Kind::Test), Ok(EvidenceMode::Local));
        assert_eq!(evidence_mode(&local, Kind::Production), Err("请先在能力中心配置对应的 B1 证据服务。".into()));
    }

    #[test]
    fn automatic_evidence_mode_fails_closed_without_a_complete_transport() {
        for config in [
            json!({}),
            json!({"evidenceMode":"auto","preflightUrl":"http://127.0.0.1:8080/preflight"}),
            json!({"evidenceMode":"unsupported","evidenceUrl":"https://evidence.example.invalid/b1"}),
        ] {
            assert!(evidence_mode(&config, Kind::Test).is_err());
        }
    }

    fn package_fixture(byte: char, name: &str, dependencies: &[&str]) -> Value {
        let id = byte.to_string().repeat(32);
        json!({"id":format!("package-{id}"),"name":name,"description":"Fixture","version":id,
            "bundle":"1".repeat(32),"enabled":true,"files":{"SKILL.md":"a".repeat(64)},
            "dependencies":dependencies,"entries":[]})
    }

    fn destination(id: &str, name: &str, port: u16, host: &str) -> Value {
        json!({"id":id,"name":name,"kind":"b1-test","enabled":true,"config":{
            "addr":format!("http://127.0.0.1:{port}/"),"evidenceUrl":format!("http://127.0.0.1:{port}/evidence"),
            "operators":["operator"],"resourceHost":host}})
    }

    fn routing_fixture(destinations: &[Value], packages: &[Value]) -> Value {
        let connectors: Vec<_> = destinations.iter().map(|c| c["id"].clone()).collect();
        let bindings: Vec<_> = packages
            .iter()
            .map(|p| json!({"skillId":p["id"],"version":p["version"],"entryIds":[]}))
            .collect();
        json!({
            "accounts":[{"id":"configured-account","enabled":true,"profileId":"p","bindingRevision":3}],
            "profiles":[{"id":"p","revision":1,"config":{"permission":"workspace"},
                "connectorIds":connectors,"skillPackageBindings":bindings}],
            "connectors":destinations,"skillPackages":packages,
        })
    }

    fn route_fixture(workspace: &Value, route: Route<'_>) -> Result<Authorization, String> {
        authorize_route(workspace, &inbound("msg", "", 0), "p", 3, route, |_| Ok(()))
    }

    #[test]
    fn explicit_url_and_attachment_select_the_same_destination_path() {
        let first = destination("test/first", "联调一", 18080, "one.example.invalid");
        let mut second = destination("联调:二", "联调二", 18081, "two.example.invalid");
        second["config"]["uploadAddr"] = json!("http://127.0.0.1:18082");
        let workspace = routing_fixture(&[first, second], &[package_fixture('a', TEST_SKILL, &[])]);
        let (one, two) = (
            connectors::token("test/first"),
            connectors::token("联调:二"),
        );
        let uri = "工业材 图片 https://two.example.invalid/fixture.png";
        let ambiguous = route_fixture(
            &workspace,
            Route::TestSubmit {
                selector: None,
                upload: false,
            },
        )
        .err()
        .unwrap();
        assert!(ambiguous.contains(&format!("联调一 · --connector {one}")));
        assert!(ambiguous.contains(&format!("联调二 · --connector {two}")));
        for (selector, host, port) in [
            (&one, "one.example.invalid", 18080),
            (&two, "two.example.invalid", 18081),
        ] {
            let raw = format!("工业材 图片 https://{host}/fixture.png --connector {selector}");
            let command = TestCommand::parse(&raw).unwrap();
            let selected = route_fixture(
                &workspace,
                Route::TestSubmit {
                    selector: command.selector,
                    upload: command.is_attachment(),
                },
            )
            .unwrap();
            assert!(!command.is_attachment());
            assert_eq!(
                assistant_endpoint(&selected.config).unwrap().port(),
                Some(port)
            );
            assert!(command.source(&selected.config, None).is_ok());
            assert_eq!(
                TestCommand::parse(uri)
                    .unwrap()
                    .source(&selected.config, None)
                    .is_ok(),
                selector == &two
            );
        }
        let raw = format!("建材 上传附件　--connector {two}");
        let attachment = TestCommand::parse(&raw).unwrap();
        assert!(attachment.is_attachment());
        let selected = route_fixture(
            &workspace,
            Route::TestSubmit {
                selector: attachment.selector,
                upload: attachment.is_attachment(),
            },
        )
        .unwrap();
        let media = crate::wecom_proto::MediaRef {
            kind: "file".into(),
            protocol: "".into(),
            url: "".into(),
            media_id: None,
            filename: Some("fixture.pdf".into()),
            aeskey: None,
        };
        let TestSource::Attachment { endpoint, biz, .. } =
            attachment.source(&selected.config, Some(&media)).unwrap()
        else {
            panic!("expected attachment input")
        };
        assert_eq!(biz, "BUILDING");
        assert_eq!(endpoint.url.port(), Some(18082));
        let choices = route_fixture(
            &workspace,
            Route::TestSubmit {
                selector: None,
                upload: true,
            },
        )
        .err()
        .unwrap();
        assert!(choices.contains(&two));
        assert!(!choices.contains(&one));
        for invalid in [
            format!("{raw} --connector {one}"),
            format!("{raw} extra"),
            "建材 上传附件 --connector".into(),
        ] {
            assert!(TestCommand::parse(&invalid).is_err());
        }
    }

    #[test]
    fn disabled_misconfigured_denied_and_foreign_test_connectors_do_not_fall_back() {
        let first = destination("valid", "获准目标", 18080, "one.example.invalid");
        let mut second = destination("bad", "不可用目标", 18081, "two.example.invalid");
        let packages = [package_fixture('a', TEST_SKILL, &[])];
        let request = Route::TestSubmit {
            selector: None,
            upload: false,
        };
        assert_eq!(
            route_fixture(&routing_fixture(&[first.clone()], &packages), request)
                .unwrap()
                .connector_id,
            "valid"
        );
        let bad = connectors::token("bad");
        for config in [
            json!({"enabled":false}),
            json!({"operators":["different-user"]}),
            json!({"resourceHost":"localhost"}),
        ] {
            let original = second["config"].take();
            second["config"] = original.clone();
            second["config"]
                .as_object_mut()
                .unwrap()
                .extend(config.as_object().unwrap().clone());
            let workspace = routing_fixture(&[first.clone(), second.clone()], &packages);
            let choices = route_fixture(&workspace, request).err().unwrap();
            assert!(
                choices.contains("获准目标")
                    && !choices.contains("不可用目标")
                    && !choices.contains(&bad)
            );
            assert!(route_fixture(
                &workspace,
                Route::TestSubmit {
                    selector: Some(&bad),
                    upload: false
                }
            )
            .is_err());
            second["config"] = original;
        }
        let mut workspace = routing_fixture(&[first, second], &packages);
        workspace["profiles"][0]["connectorIds"] = json!(["valid"]);
        assert!(route_fixture(
            &workspace,
            Route::TestSubmit {
                selector: Some(&bad),
                upload: false
            }
        )
        .is_err());
        workspace["profiles"][0]["config"]["permission"] = json!("read");
        assert!(route_fixture(&workspace, request)
            .err()
            .unwrap()
            .contains("可执行操作"));
    }

    #[test]
    fn production_requires_one_binding_and_current_declared_dependencies() {
        let prod = json!({"id":"prod","name":"Production fixture","kind":"b1-production","enabled":true,
            "config":{"addr":"https://report.example.invalid/nlp/B1/steel/callback",
            "evidenceUrl":"https://evidence.example.invalid/b1","operators":["operator"]}});
        let packages = [
            package_fixture('a', PROD_SKILL, &[LOG_SKILL, TEST_SKILL]),
            package_fixture('b', LOG_SKILL, &[]),
            package_fixture('c', TEST_SKILL, &[]),
        ];
        let workspace = routing_fixture(&[prod.clone()], &packages);
        let selected = route_fixture(&workspace, Route::Production).unwrap();
        assert_eq!(selected.connector_id, "prod");
        assert!(!selected.write_allowed);
        let mut disabled = prod.clone();
        disabled["id"] = json!("disabled");
        disabled["enabled"] = json!(false);
        let duplicates = routing_fixture(&[prod, disabled], &packages);
        assert!(route_fixture(&duplicates, Route::Production)
            .err()
            .unwrap()
            .contains("多个"));
        for (section, index, key, value) in [
            ("skillPackages", 0, "dependencies", json!([TEST_SKILL])),
            ("skillPackages", 0, "enabled", json!(false)),
            ("skillPackages", 1, "enabled", json!(false)),
            ("skillPackages", 1, "version", json!("f".repeat(32))),
            ("skillPackages", 2, "enabled", json!(false)),
        ] {
            let mut invalid = workspace.clone();
            invalid[section][index][key] = value;
            assert!(route_fixture(&invalid, Route::Production).is_err());
        }
        assert!(authorize_route(
            &workspace,
            &inbound("msg", "", 0),
            "p",
            3,
            Route::Production,
            |skill| {
                if skill.name == LOG_SKILL {
                    Err("技能文件已变化".into())
                } else {
                    Ok(())
                }
            }
        )
        .is_err());
    }

    #[test]
    fn status_keeps_the_recorded_target_and_legacy_status_uses_only_its_unchanged_fingerprint() {
        let first = destination("first", "联调一", 18080, "one.example.invalid");
        let second = destination("联调:二", "联调二", 18081, "two.example.invalid");
        let packages = [package_fixture('a', TEST_SKILL, &[])];
        let mut workspace = routing_fixture(&[first, second.clone()], &packages);
        let toggle = connectors::token("联调:二");
        let selected = route_fixture(
            &workspace,
            Route::TestSubmit {
                selector: Some(&toggle),
                upload: false,
            },
        )
        .unwrap();
        let msg = inbound("msg", "", 0);
        let old_fingerprint = digest(&json!([
            workspace["accounts"][0],
            "p",
            1,
            packages[0]["id"],
            packages[0]["version"],
            second
        ]));
        assert_eq!(selected.fingerprint, old_fingerprint);
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE im_b1_test_runs (
            request_id TEXT PRIMARY KEY, owner TEXT NOT NULL, authorization TEXT NOT NULL,
            inbound_id TEXT NOT NULL, resource TEXT NOT NULL, created INTEGER NOT NULL,
            state TEXT NOT NULL, task_id TEXT, callbacks INTEGER NOT NULL DEFAULT 0,
            row_count INTEGER, callback_digest TEXT, UNIQUE(owner,inbound_id));",
        )
        .unwrap();
        db.execute("INSERT INTO im_b1_test_runs VALUES (?1,?2,?3,'old-id','old-resource',100,'unknown','task-1',3,20,'callback-1')",
            params!["old-run", msg.owner(), old_fingerprint]).unwrap();
        schema(&db).unwrap();
        schema(&db).unwrap();
        let old = load_test_run(&db, &msg, "old-run").unwrap();
        assert!(old.connector_id.is_none());
        assert_eq!(old.state, "unknown");
        assert_eq!(old.task.as_deref(), Some("task-1"));
        assert_eq!(
            (old.callbacks, old.rows, old.sha.as_deref()),
            (3, Some(20), Some("callback-1"))
        );
        assert_eq!(
            route_fixture(&workspace, old.route()).unwrap().connector_id,
            "联调:二"
        );
        assert!(load_test_run(
            &db,
            &Inbound {
                user: "someone-else",
                ..msg
            },
            "old-run"
        )
        .is_err());

        let resource = test_resource_key(
            &assistant_endpoint(&selected.config).unwrap(),
            "test-material",
        );
        assert_eq!(
            register_test(&db, &msg, &selected, "current-run", &resource).unwrap(),
            None
        );
        let current = load_test_run(&db, &msg, "current-run").unwrap();
        assert_eq!(current.connector_id.as_deref(), Some("联调:二"));
        assert_eq!(
            route_fixture(&workspace, current.route())
                .unwrap()
                .connector_id,
            "联调:二"
        );
        let replay = route_fixture(
            &workspace,
            Route::TestSubmit {
                selector: Some(&connectors::token("first")),
                upload: false,
            },
        )
        .unwrap();
        assert_eq!(
            register_test(&db, &msg, &replay, "retry", "different-source")
                .unwrap()
                .as_deref(),
            Some("current-run")
        );
        let other_message = Inbound {
            message_id: "different-message",
            ..msg
        };
        assert!(register_test(&db, &other_message, &selected, "other-run", &resource).is_err());
        assert_eq!(
            route_fixture(
                &workspace,
                Route::TestRun {
                    connector_id: Some("first"),
                    fingerprint: &current.fingerprint
                }
            )
            .err()
            .as_deref(),
            Some(TEST_AUTH_CHANGED)
        );

        for field in ["disable", "unbind", "endpoint", "revision", "duplicate"] {
            let mut changed = workspace.clone();
            match field {
                "disable" => changed["connectors"][1]["enabled"] = json!(false),
                "unbind" => changed["profiles"][0]["connectorIds"] = json!(["first"]),
                "endpoint" => {
                    changed["connectors"][1]["config"]["evidenceUrl"] =
                        json!("http://127.0.0.1:18081/changed")
                }
                "revision" => changed["profiles"][0]["revision"] = json!(2),
                _ => {
                    changed["profiles"][0]["connectorIds"] = json!(["first", "联调:二", "联调:二"])
                }
            }
            for run in [&old, &current] {
                assert_eq!(
                    route_fixture(&changed, run.route()).err().as_deref(),
                    Some(TEST_AUTH_CHANGED),
                    "{field}"
                );
            }
        }
        workspace["profiles"][0]["connectorIds"] = json!(["联调:二", "first"]);
        assert_eq!(
            route_fixture(&workspace, current.route())
                .unwrap()
                .connector_id,
            "联调:二"
        );
    }

    fn draft_fixture() -> Draft {
        Draft {
            proof: "evidence-1".into(),
            request_id: "rid-42".into(),
            payload: json!({"nlpMsgDTO":{"msgId":"business-42"},"skuList":[{"price":2500}]}),
            target: "https://reports.example.invalid/nlp/B1/steel/callback".into(),
        }
    }

    #[test]
    fn terminal_evidence_releases_interrupted_submission_after_worker_exits() {
        let db = db();
        let mut first = inbound("interrupted-ingress", "", 0);
        first.session = "interrupted-test-session";
        let next = Inbound {
            message_id: "next-ingress",
            ..first
        };
        let authorization = Authorization {
            connector_id: "chosen-test".into(),
            fingerprint: "binding-1".into(),
            config: Value::Null,
            write_allowed: true,
        };
        let rid = "interrupted-run";
        let source = "same-material";
        register_test(&db, &first, &authorization, rid, source).unwrap();
        db.execute(
            "UPDATE im_b1_test_runs SET state='submitting' WHERE request_id=?1",
            [rid],
        )
        .unwrap();
        assert!(register_test(&db, &next, &authorization, "next-run", source).is_err());

        let mut proof: TestEvidence = serde_json::from_value(json!({
            "requestId":rid,"checkedAtMs":now_ms(),"parentStatus":"running","terminal":true
        }))
        .unwrap();
        assert!(!reconcile_test_run(&db, &first, rid, &authorization, &proof).unwrap());
        proof.parent_status = "completed".into();
        let (worker, _cancel) = TestJob::reserve(&first, rid).unwrap();
        assert!(!reconcile_test_run(&db, &first, rid, &authorization, &proof).unwrap());
        drop(worker);

        let wrong = Authorization {
            connector_id: "other".into(),
            ..authorization.clone()
        };
        assert!(!reconcile_test_run(&db, &first, rid, &wrong, &proof).unwrap());
        assert!(reconcile_test_run(&db, &first, rid, &authorization, &proof).unwrap());
        assert_eq!(
            load_test_run(&db, &first, rid).unwrap().state,
            "evidence_complete"
        );
        assert!(
            register_test(&db, &next, &authorization, "next-run", source)
                .unwrap()
                .is_none()
        );
    }

    fn preview(db: &Connection, delivered: Option<bool>) {
        let origin = inbound("preview-msg-id", "补偿预览 business-42", CREATED);
        start_preview(db, &origin, "business-42", "auth-1", CREATED).unwrap();
        assert!(save_preview(db, &origin, &ApprovalDraft::from(&draft_fixture()), CODE).unwrap());
        if let Some(result) = delivered {
            mark_delivery(db, &origin, result, DELIVERED).unwrap();
        }
    }

    #[test]
    fn exact_next_confirmation_is_consumed_once_by_same_scope() {
        let mut db = db();
        preview(&db, Some(true));
        let confirm = inbound("confirm-msg-id", CODE, DELIVERED + 1);
        for mismatch in [
            Inbound {
                user: "someone-else",
                ..confirm
            },
            Inbound {
                session: "different-chat",
                ..confirm
            },
            Inbound {
                bot: "other-robot",
                ..confirm
            },
            Inbound {
                account_id: "other-account",
                ..confirm
            },
        ] {
            assert!(matches!(
                consume_message(&mut db, &mismatch, DELIVERED + 2).unwrap(),
                Pending::None
            ));
        }
        let repeat = Inbound {
            message_id: "preview-msg-id",
            ..confirm
        };
        assert!(matches!(
            consume_message(&mut db, &repeat, DELIVERED + 2).unwrap(),
            Pending::Duplicate
        ));
        let permitted = consume_message(&mut db, &confirm, DELIVERED + 2).unwrap();
        assert!(
            matches!(permitted, Pending::Approved { message_id, authorization, draft, expires }
            if message_id == "business-42" && authorization == "auth-1"
                && draft.matches(&draft_fixture()) && expires == DELIVERED + APPROVAL_MS)
        );
        assert!(matches!(
            consume_message(&mut db, &confirm, DELIVERED + 2).unwrap(),
            Pending::None
        ));
    }

    #[test]
    fn missing_delivery_other_messages_old_codes_and_expiration_fail_closed() {
        let valid = inbound("confirm-msg-id", CODE, DELIVERED + 1);
        for (delivered, msg, time) in [
            (None, valid, DELIVERED + 2),
            (
                Some(true),
                Inbound {
                    previous_message_id: Some("earlier-message-pending-dispatch"),
                    ..valid
                },
                DELIVERED + 2,
            ),
            (
                Some(true),
                Inbound {
                    text: "确认执行补偿 0000000000000000",
                    ..valid
                },
                DELIVERED + 2,
            ),
            (
                Some(true),
                Inbound {
                    text: "确认执行补偿 A1B2C3D4E5F60789\n",
                    ..valid
                },
                DELIVERED + 2,
            ),
            (
                Some(true),
                Inbound {
                    text: "撤回",
                    ..valid
                },
                DELIVERED + 2,
            ),
            (
                Some(true),
                Inbound {
                    text: "补偿核查 business-42",
                    ..valid
                },
                DELIVERED + 2,
            ),
            (
                Some(true),
                Inbound {
                    plain_private: false,
                    ..valid
                },
                DELIVERED + 2,
            ),
            (
                Some(true),
                Inbound {
                    arrived_ms: DELIVERED,
                    ..valid
                },
                DELIVERED + 2,
            ),
            (Some(true), valid, DELIVERED + APPROVAL_MS + 1),
        ] {
            let mut db = db();
            preview(&db, delivered);
            assert!(matches!(
                consume_message(&mut db, &msg, time).unwrap(),
                Pending::Cancelled
            ));
            assert!(matches!(
                consume_message(&mut db, &valid, time).unwrap(),
                Pending::None
            ));
        }
        let mut db = db();
        preview(&db, Some(false));
        assert!(matches!(
            consume_message(&mut db, &valid, DELIVERED + 2).unwrap(),
            Pending::None
        ));
    }

    #[test]
    fn reservation_is_durable_and_shared_by_parallel_confirmations() {
        struct FixturePath(std::path::PathBuf);
        impl Drop for FixturePath {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let fixture = FixturePath(std::env::temp_dir().join(format!(
            "workbench-b1-fixture-{:032x}.db",
            rand::random::<u128>()
        )));
        let path = fixture.0.clone();
        let conn = Connection::open(&path).unwrap();
        schema(&conn).unwrap();
        drop(conn);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let contenders: Vec<_> = (0..2)
            .map(|_| {
                let barrier = barrier.clone();
                let path = path.clone();
                std::thread::spawn(move || {
                    let conn = Connection::open(path).unwrap();
                    conn.busy_timeout(Duration::from_secs(3)).unwrap();
                    conn.pragma_update(None, "synchronous", 1).unwrap();
                    barrier.wait();
                    reserve_send(
                        &conn,
                        "business-42",
                        &ApprovalDraft::from(&draft_fixture()),
                        3_000,
                    )
                    .is_ok()
                })
            })
            .collect();
        assert_eq!(
            contenders
                .into_iter()
                .map(|t| t.join().unwrap())
                .filter(|ok| *ok)
                .count(),
            1
        );
        let conn = Connection::open(path).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT state FROM im_b1_sends WHERE message_id='business-42'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
            "unknown"
        );
        assert!(start_preview(
            &conn,
            &inbound("new-preview", "", 4_000),
            "business-42",
            "other-auth",
            4_000
        )
        .is_err());
        assert!(reserve_send(
            &conn,
            "business-42",
            &ApprovalDraft::from(&draft_fixture()),
            4_000
        )
        .is_err());
    }

    fn lookup_fixture() -> (ProductionEvidence, Url) {
        let target = Url::parse(&draft_fixture().target).unwrap();
        let row = json!({"productLine":7,"material":"Q235","specification":"2x3","price":3530,
            "factory":"钢厂","warehouse":"仓库","remark":"含税"});
        let evidence = serde_json::from_value(json!({
            "checkedAtMs":2_000,"evidenceRevision":"artifact-v1","deploymentRevision":"build-v1",
            "sourceSha256":"a".repeat(64),"target":target.as_str(),"taskId":"task-42","supplier":"供应商",
            "updateScope":"该供应商指定品线","originalReportSkipped":true,"noPriorWrite":true,
            "noInFlight":true,"noNewerQuote":true,"complete":true,
            "original":{"nlpMsgDTO":{"msgId":"business-42","requestId":"rid-42","corpId":"org","customerId":"cust",
                "industry":4,"labels":7,"channel":"product_line"}, "recognitionMeta":{"parserKind":"B1","status":"failed"}, "skuList":[]},
            "retest":{"msgId":"business-42","requestId":"rid-42","recognitionMeta":{"parserKind":"B1","status":"completed","preparedText":"原件"},"skuList":[row.clone()]},
            "gold":[row],"sourceRowCount":1,"excludedRowCount":0
        })).unwrap();
        (evidence, target)
    }

    #[test]
    fn refreshed_proof_must_have_exactly_the_approved_snapshot() {
        let (mut proof, target) = lookup_fixture();
        let first = draft(&proof, "business-42", &target, 2_010).unwrap();
        let approved = ApprovalDraft::from(&first);
        proof.checked_at_ms = 2_020;
        assert!(approved.matches(&draft(&proof, "business-42", &target, 2_021).unwrap()));
        proof.retest["skuList"][0]["remark"] = json!("不含税");
        assert!(draft(&proof, "business-42", &target, 2_021).is_err());
        proof.gold[0]["remark"] = json!("不含税");
        assert!(!approved.matches(&draft(&proof, "business-42", &target, 2_021).unwrap()));
        proof.no_in_flight = false;
        assert!(draft(&proof, "business-42", &target, 2_021).is_err());
    }

    #[test]
    fn assistant_connector_supports_local_and_remote_test_origins() {
        let cases = [
            ("http://127.0.0.1:8080", "http://127.0.0.1:8080", true),
            ("http://localhost.:8080/", "http://localhost:8080", true),
            (
                "assistant.example.invalid",
                "https://assistant.example.invalid",
                false,
            ),
            (
                "http://assistant.example.invalid",
                "http://assistant.example.invalid",
                false,
            ),
            (
                "https://assistant.example.invalid:8443/",
                "https://assistant.example.invalid:8443",
                false,
            ),
        ];
        let mut connector = json!({"kind":"b1-test","config":{
            "evidenceUrl":"https://evidence.example.invalid/b1","operators":["alice"],
            "resourceHost":"materials.example.invalid"}});
        for (input, origin, local) in cases {
            connector["config"]["addr"] = json!(input);
            check_connector(&connector).unwrap();
            let url = assistant_endpoint(&connector["config"]).unwrap();
            assert_eq!(url.as_str(), format!("{origin}/api/steel/ai/recognize"));
            assert_eq!(local_host(&url), local);
        }
        for input in [
            "",
            "ftp://assistant.example.invalid",
            "https://user@assistant.example.invalid",
            "https://assistant.example.invalid/other",
            "https://assistant.example.invalid/?x=1",
            "https://assistant.example.invalid/#",
            "assistant.example.invalid/anything/..",
        ] {
            assert!(
                assistant_endpoint(&json!({"addr":input})).is_err(),
                "{input}"
            );
        }
        for evidence_url in ["http://127.0.0.1:8090/b1", "https://localhost/b1"] {
            connector["config"]["evidenceUrl"] = json!(evidence_url);
            assert!(check_connector(&connector).is_err());
        }
    }

    #[test]
    fn remote_test_uses_only_the_registered_callback_and_distinguishes_evidence() {
        let rid = "rid-remote";
        let receiver = Url::parse("https://evidence.example.invalid/b1").unwrap();
        let assistant = assistant_endpoint(&json!({"addr":"assistant.example.invalid"})).unwrap();
        let material = TestMaterial {
            biz: "steel",
            kind: "image",
            url: Url::parse("https://materials.example.invalid/example.png").unwrap(),
        };
        let mut isolation: TestIsolation = serde_json::from_value(json!({"requestId":rid,"checkedAtMs":2000,
            "assistantEndpoint":assistant.as_str(),"resourceHost":"materials.example.invalid","isolatedSplitter":true,
            "isolatedNlp":true,"productionEgressBlocked":true,"sharedQueueDisabled":true,"assistantForceRefresh":true})).unwrap();
        assert!(isolation.permits(rid, &assistant, "materials.example.invalid", None, 2001));
        assert!(isolation.remote_callback(&receiver, rid).is_none());
        let path = format!("/b1-test/callback/{}/{rid}", "a".repeat(32));
        let valid = format!("https://evidence.example.invalid{path}");
        for value in [
            format!("http://evidence.example.invalid{path}"),
            format!("https://other.example.invalid{path}"),
            format!("https://localhost{path}"),
            format!("https://evidence.example.invalid{path}-old"),
            format!("https://evidence.example.invalid{path}?key=bad"),
        ] {
            isolation.callback_url = Some(value);
            assert!(isolation.remote_callback(&receiver, rid).is_none());
        }
        isolation.callback_url = Some(valid.clone());
        let callback = isolation.remote_callback(&receiver, rid).unwrap();
        let request = test_submission(rid, &material, callback.as_str());
        assert_eq!(request["callbackUrl"], valid);
        assert_eq!(request["callbackContext"]["requestId"], rid);
        assert_eq!(request["async"], true);

        let mut evidence: TestEvidence =
            serde_json::from_value(json!({"requestId":rid,"checkedAtMs":2100,
            "parentStatus":"completed","terminal":true,"callbackSha256":"unverified"}))
            .unwrap();
        let run = TestRun {
            connector_id: None,
            fingerprint: String::new(),
            state: "accepted".into(),
            task: None,
            callbacks: 0,
            rows: None,
            sha: None,
        };
        assert!(!evidence.callback_verified(&run, true));
        evidence.callback_sha256 = Some("a".repeat(64));
        assert!(evidence.callback_verified(&run, true));
        assert!(!evidence.callback_verified(&run, false));
    }

    #[test]
    fn connector_validation_and_test_isolation_require_allowed_targets() {
        let connector = json!({"kind":"b1-test","config":{"addr":"http://127.0.0.1:8080",
            "evidenceUrl":"http://127.0.0.1:8090/b1","operators":["alice"],"resourceHost":"materials.example.invalid"}});
        check_connector(&connector).unwrap();
        let config = &connector["config"];
        let assistant = assistant_endpoint(config).unwrap();
        let TestSource::Url(material) = TestCommand::parse(
            "工业材 图片 https://materials.example.invalid/example.png?signature=fixture",
        )
        .unwrap()
        .source(config, None)
        .unwrap() else {
            panic!("expected URL input")
        };
        for raw in [
            "工业材 图片 https://materials.example.invalid.evil.invalid/example.png",
            "工业材 图片 https://materials.example.invalid:8080/example.png",
        ] {
            assert!(TestCommand::parse(raw)
                .unwrap()
                .source(config, None)
                .is_err());
        }
        let mut proof: TestIsolation = serde_json::from_value(json!({"requestId":"rid-1","checkedAtMs":2_000,
            "assistantEndpoint":assistant.as_str(),"resourceHost":"materials.example.invalid","isolatedSplitter":true,"isolatedNlp":true,
            "productionEgressBlocked":true,"sharedQueueDisabled":true,"assistantForceRefresh":true})).unwrap();
        let host = material.url.host_str().unwrap();
        assert!(proof.permits("rid-1", &assistant, host, None, 2_001));
        assert!(!proof.permits("rid-old", &assistant, host, None, 2_001));
        assert!(!proof.permits("rid-1", &assistant, host, None, 2_001 + EVIDENCE_AGE_MS));
        let upload =
            Url::parse("https://upload.example.invalid/admin-api/infra/file/upload").unwrap();
        assert!(!proof.permits("rid-1", &assistant, host, Some(&upload), 2_001));
        proof.isolated_upload = Some(true);
        proof.upload_endpoint = Some(upload.to_string());
        assert!(proof.permits("rid-1", &assistant, host, Some(&upload), 2_001));
        proof.production_egress_blocked = false;
        assert!(!proof.permits("rid-1", &assistant, host, None, 2_001));
        assert!(report_endpoint(
            &json!({"addr":"https://report.example.invalid/pmys.saas.report.service/nlp/B1/steel/callback"})
        )
        .is_ok());
        assert!(report_endpoint(
            &json!({"addr":"https://report.example.invalid/other/nlp/B1/steel/callback"})
        )
        .is_err());
        assert!(report_endpoint(
            &json!({"addr":"http://report.example.invalid/nlp/B1/steel/callback"})
        )
        .is_err());
        assert!(report_endpoint(
            &json!({"addr":"https://[::ffff:127.0.0.1]/nlp/B1/steel/callback"})
        )
        .is_err());
        let mut with_auth = connector;
        with_auth["config"]["header"] = json!("Bearer fixture");
        assert!(check_connector(&with_auth).is_err());
    }

    async fn fixture_server(status: &str, body: &str) -> (Url, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let response = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        (
            url,
            tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut received = Vec::new();
                let mut buffer = [0; 4096];
                let body_start = loop {
                    let size = stream.read(&mut buffer).await.unwrap();
                    assert!(size > 0);
                    received.extend_from_slice(&buffer[..size]);
                    if let Some(at) = received.windows(4).position(|b| b == b"\r\n\r\n") {
                        break at + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&received[..body_start]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                let buffered = received.len();
                received.resize(body_start + length, 0);
                stream.read_exact(&mut received[buffered..]).await.unwrap();
                stream.write_all(response.as_bytes()).await.unwrap();
                assert!(
                    tokio::time::timeout(Duration::from_millis(100), listener.accept())
                        .await
                        .is_err()
                );
                String::from_utf8(received).unwrap()
            }),
        )
    }

    fn received_body(request: &str) -> Value {
        serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
    }

    #[tokio::test]
    async fn test_material_flow_correlates_submission_callback_and_status() {
        let client = client().unwrap();
        let db = db();
        let rid = "rid-integrated-test";
        let source = "https://materials.example.invalid/fixture.png";
        let mut inbound = inbound("integrated-test-msg", "", now_ms());
        inbound.session = "integrated-test-session";
        let (assistant_origin, assistant_server) = fixture_server(
            "200 OK",
            r#"{"success":true,"data":{"taskId":42,"status":"submitted"}}"#,
        )
        .await;
        let config = json!({"addr":assistant_origin,"resourceHost":"materials.example.invalid"});
        let assistant = assistant_endpoint(&config).unwrap();
        let (preflight_url, preflight_server) = fixture_server("200 OK", &json!({
            "requestId":rid,"checkedAtMs":now_ms(),"assistantEndpoint":assistant,
            "resourceHost":"materials.example.invalid","isolatedSplitter":true,"isolatedNlp":true,
            "productionEgressBlocked":true,"sharedQueueDisabled":true,"assistantForceRefresh":true
        }).to_string()).await;
        let mut connector = destination("chosen", "Test fixture", 1, "materials.example.invalid");
        connector["config"]["addr"] = json!(assistant_origin);
        connector["config"]["evidenceUrl"] = json!(preflight_url);
        let workspace = routing_fixture(&[connector], &[package_fixture('d', TEST_SKILL, &[])]);
        let command_text = format!("工业材 图片 {source}");
        let command = TestCommand::parse(&command_text).unwrap();
        let authorization = authorize_route(
            &workspace,
            &inbound,
            "p",
            3,
            Route::TestSubmit {
                selector: command.selector,
                upload: command.is_attachment(),
            },
            |_| Ok(()),
        )
        .unwrap();
        let TestSource::Url(material) = command.source(&authorization.config, None).unwrap() else {
            panic!("expected URL input");
        };
        let resource = test_resource_key(&assistant, source);
        register_test(&db, &inbound, &authorization, rid, &resource).unwrap();
        let request = json!({"operation":"testPreflight","requestId":rid,
            "assistantEndpoint":assistant,"resourceHost":"materials.example.invalid"});
        let preflight: TestIsolation =
            evidence(&client, &authorization.config, Kind::Test, &request)
                .await
                .unwrap();
        assert!(preflight.permits(rid, &assistant, "materials.example.invalid", None, now_ms()));
        assert_eq!(received_body(&preflight_server.await.unwrap()), request);

        let (callback_url, _guard, mut callbacks) = local_test_callback(rid).await.unwrap();
        let submission = test_submission(rid, &material, &callback_url);
        assert_eq!(
            submit_test(&client, assistant, &submission)
                .await
                .as_deref(),
            Some("42")
        );
        let wire = assistant_server.await.unwrap();
        assert!(wire.starts_with("POST /api/steel/ai/recognize HTTP/1.1"));
        assert_eq!(received_body(&wire), submission);
        assert_eq!(submission["content"], source);
        let payload = json!({"nlpMsgDTO":{"msgId":rid,"requestId":rid},"skuList":[{"price":3530}]});
        let mut summary = CallbackSummary::default();
        for _ in 0..2 {
            let receipt = client
                .post(&callback_url)
                .json(&payload)
                .send()
                .await
                .unwrap();
            assert_eq!(receipt.status(), StatusCode::OK);
            let callback = tokio::time::timeout(Duration::from_secs(1), callbacks.recv())
                .await
                .unwrap()
                .unwrap();
            summary.register(&callback);
        }
        assert_eq!(summary.count, 2);
        assert!(!summary.conflicting);
        db.execute(
            "UPDATE im_b1_test_runs SET state='callback_received',task_id='42',callbacks=?2,
            row_count=?3,callback_digest=?4 WHERE request_id=?1",
            params![rid, summary.count, summary.rows, summary.fingerprint],
        )
        .unwrap();

        let (status_url, status_server) = fixture_server("200 OK", &json!({
            "requestId":rid,"checkedAtMs":now_ms(),"parentStatus":"completed","terminal":true,
            "ocrFresh":true,"nlpFresh":true,"callbackSha256":digest(&payload),"expectedRows":1,"matchedRows":1
        }).to_string()).await;
        let request = json!({"operation":"testStatus","requestId":rid});
        let status: TestEvidence = evidence(
            &client,
            &json!({"evidenceUrl":status_url}),
            Kind::Test,
            &request,
        )
        .await
        .unwrap();
        assert_eq!(received_body(&status_server.await.unwrap()), request);
        let run = load_test_run(&db, &inbound, rid).unwrap();
        assert!(status.callback_verified(&run, false));
        assert_eq!(status.ocr_fresh.zip(status.nlp_fresh), Some((true, true)));
        assert_eq!(status.matched_rows.zip(status.expected_rows), Some((1, 1)));
        assert!(reconcile_test_run(&db, &inbound, rid, &authorization, &status).unwrap());
    }

    #[tokio::test]
    async fn production_fixture_connects_verified_preview_to_one_report_post_and_verification() {
        let client = client().unwrap();
        let mut db = db();
        let msg = "business-42";
        let (mut proof, target) = lookup_fixture();
        proof.checked_at_ms = CREATED;
        let preview = draft(&proof, msg, &target, CREATED).unwrap();
        let original = inbound("preview-msg-id", "补偿预览 business-42", CREATED);
        start_preview(&db, &original, msg, "auth-1", CREATED).unwrap();
        assert!(save_preview(&db, &original, &ApprovalDraft::from(&preview), CODE).unwrap());
        mark_delivery(&db, &original, true, DELIVERED).unwrap();

        let confirmation = inbound("confirm-fixture", CODE, DELIVERED + 1);
        let mut wrong_actor = confirmation;
        wrong_actor.user = "other-operator";
        assert!(matches!(
            consume_message(&mut db, &wrong_actor, DELIVERED + 1).unwrap(),
            Pending::None
        ));
        let Pending::Approved {
            message_id,
            draft: approved,
            ..
        } = consume_message(&mut db, &confirmation, DELIVERED + 1).unwrap()
        else {
            panic!("expected delivered preview to be approved by the original operator");
        };
        assert_eq!(message_id, msg);
        proof.checked_at_ms = DELIVERED + 1;
        let refreshed = draft(&proof, msg, &target, DELIVERED + 1).unwrap();
        assert!(approved.matches(&refreshed));
        reserve_send(&db, msg, &approved, DELIVERED + 1).unwrap();
        assert!(reserve_send(&db, msg, &approved, DELIVERED + 1).is_err());
        assert!(matches!(
            consume_message(&mut db, &confirmation, DELIVERED + 1).unwrap(),
            Pending::None
        ));

        // Simulate Report at the transport boundary. The approved production
        // target itself is still validated as a dedicated HTTPS endpoint.
        let (url, report_server) = fixture_server(
            "200 OK",
            r#"{"success":true,"code":0,
            "data":{"msgId":"business-42","requestId":"rid-42","skuCount":1}}"#,
        )
        .await;
        assert_eq!(report_endpoint(&json!({"addr":target})).unwrap(), target);
        assert!(
            post_once(
                &client,
                url.join(target.path()).unwrap(),
                None,
                msg,
                &refreshed
            )
            .await
        );
        let wire = report_server.await.unwrap();
        assert!(wire.starts_with("POST /nlp/B1/steel/callback HTTP/1.1"));
        assert_eq!(received_body(&wire), refreshed.payload);

        let (url, verify_server) = fixture_server(
            "200 OK",
            r#"{"messageId":"business-42",
            "requestId":"rid-42","reportAccepted":true,"txMsgDelivered":true,"matched":true,
            "written":1,"failed":0,"uniqueProducts":1,"fieldsMatched":true,"pushed":1}"#,
        )
        .await;
        let request = json!({"operation":"verify","messageId":msg,"requestId":approved.request_id});
        let response = client.post(url).json(&request).send().await.unwrap();
        let result: ProductionStatus = response_json(response).await.unwrap();
        assert_eq!(received_body(&verify_server.await.unwrap()), request);
        assert_eq!(
            (result.message_id.as_str(), result.request_id.as_str()),
            (msg, approved.request_id.as_str())
        );
        assert_eq!(
            (result.report_accepted, result.written, result.pushed),
            (Some(true), Some(1), Some(1))
        );
    }

    #[tokio::test]
    async fn loopback_receipts_do_not_retry_or_turn_test_acceptance_into_final_evidence() {
        let client = client().unwrap();
        let (url, server) = fixture_server("200 OK", r#"{"code":0,"success":true}"#).await;
        let report_config =
            json!({"header":"Bearer evidence-fixture", "reportHeader":"Bearer report-fixture"});
        let report_auth = authorization_header(&report_config, "reportHeader").unwrap();
        assert!(post_once(&client, url, report_auth, "business-42", &draft_fixture()).await);
        let received = server.await.unwrap();
        assert!(received.starts_with("POST / HTTP/1.1"));
        assert!(received.contains("\"msgId\":\"business-42\""));
        assert!(received.contains("authorization: Bearer report-fixture"));
        assert!(!received.contains("evidence-fixture"));
        let (url, server) = fixture_server("200 OK", "{}").await;
        let evidence_config = json!({"evidenceUrl":url,"reportHeader":"Bearer report-fixture"});
        let _: Value = evidence(
            &client,
            &evidence_config,
            Kind::Test,
            &json!({"operation":"testPreflight"}),
        )
        .await
        .unwrap();
        assert!(!server.await.unwrap().contains("authorization:"));
        let (url, server) = fixture_server(
            "200 OK",
            r#"{"success":true,"data":{"taskId":8,"status":"submitted"}}"#,
        )
        .await;
        assert_eq!(
            submit_test(&client, url, &json!({"requestId":"rid-42"}))
                .await
                .as_deref(),
            Some("8")
        );
        server.await.unwrap();
        let (url, server) =
            fixture_server("200 OK", r#"{"success":true,"data":{"taskId":8}}"#).await;
        assert!(submit_test(&client, url, &json!({"requestId":"rid-42"}))
            .await
            .is_none());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn report_redirect_is_never_followed() {
        let destination = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let location = format!(
            "307 Temporary Redirect\r\nLocation: http://{}/elsewhere",
            destination.local_addr().unwrap()
        );
        let (target, server) = fixture_server(&location, "").await;
        assert!(
            !post_once(
                &client().unwrap(),
                target,
                Some(header::HeaderValue::from_static("Bearer report-fixture")),
                "business-42",
                &draft_fixture()
            )
            .await
        );
        server.await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(100), destination.accept())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn platform_upload_posts_one_attachment_and_only_accepts_configured_resource_host() {
        let allowed = "materials.example.invalid";
        let upload_body =
            r#"{"code":0,"data":"https://materials.example.invalid/fixture.pdf?token=fixture"}"#;
        let (origin, server) = fixture_server("200 OK", upload_body).await;
        let config =
            json!({"uploadAddr":origin.as_str(),"uploadTenant":"fixture-1","resourceHost":allowed});
        let media = crate::wecom_proto::MediaRef {
            kind: "file".into(),
            protocol: "".into(),
            url: "".into(),
            media_id: None,
            filename: Some("original.pdf".into()),
            aeskey: None,
        };
        let bytes = b"%PDF-1.5 synthetic fixture".to_vec();
        assert_eq!(verified_extension(&media, &bytes), Some(("FILE", "pdf")));
        assert!(verified_extension(&media, b"PK\x03\x04").is_none());
        let uploaded = upload_once(
            &client().unwrap(),
            upload_endpoint(&config).unwrap(),
            bytes,
            "pdf",
            &config,
        )
        .await
        .unwrap();
        assert_eq!(uploaded.host_str(), Some(allowed));
        let received = server.await.unwrap();
        assert!(received.starts_with("POST /admin-api/infra/file/upload HTTP/1.1"));
        assert!(received.contains("tenant-id: fixture-1"));
        assert!(!received.contains("authorization:"));
        assert!(received.contains("name=\"path\"\r\n\r\nb1-e2e-test"));
        assert!(received.contains("name=\"file\"; filename="));
        assert!(received.contains("%PDF-1.5 synthetic fixture"));
        assert!(!received.contains("original.pdf"));
        assert!(material_url("https://other.example.invalid/fixture.pdf", &config).is_err());
        assert!(upload_endpoint(
            &json!({"uploadAddr":origin.as_str(),"uploadHeader":"Bearer local-fixture"})
        )
        .is_err());
    }

    #[tokio::test]
    async fn loopback_callback_rejects_wrong_identity_and_distinguishes_duplicates() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/nonce", listener.local_addr().unwrap());
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let _server = CallbackGuard(tokio::spawn(callback_listener(
            listener,
            "/nonce".into(),
            "rid-42".into(),
            tx,
        )));
        let client = client().unwrap();
        let wrong = json!({"nlpMsgDTO":{"msgId":"other-run"},"skuList":[]});
        assert_eq!(
            client
                .post(&url)
                .json(&wrong)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        let valid = json!({"nlpMsgDTO":{"msgId":"rid-42"},"skuList":[{"price":3530}]});
        let conflict = json!({"nlpMsgDTO":{"msgId":"rid-42"},"skuList":[{"price":3590}]});
        let mut state = CallbackSummary::default();
        for (payload, conflicting) in [(&valid, false), (&valid, false), (&conflict, true)] {
            assert_eq!(
                client
                    .post(&url)
                    .json(payload)
                    .send()
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );
            let payload = rx.try_recv().unwrap();
            state.register(&payload);
            assert_eq!(state.conflicting, conflicting);
        }
        assert_eq!(state.count, 3);
        assert_eq!(state.rows, Some(1));
    }
}
