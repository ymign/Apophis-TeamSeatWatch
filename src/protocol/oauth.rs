use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use chrono::{DateTime, Utc};
use rand::RngCore;
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::models::{StoredPersonalSession, Sub2ExportTemplate};
use crate::protocol::{
    AccountHttp, BROWSER_ACCEPT_LANG, BROWSER_AUTH_UA, BROWSER_OAI_LANG, OFFICIAL_AUTH_BASE,
    OFFICIAL_CHAT_BASE, ProtocolError,
};

pub const CODEX_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
pub const CODEX_REDIRECT_URI: &str = "http://localhost:1455/auth/callback";
pub const CODEX_SCOPE: &str = "openid profile email offline_access";
const MAX_OAUTH_HOPS: usize = 12;

/// Codex OAuth 阶段实时进度通知事件（用于同步更新数据库实时步骤 + 写结构化执行日志）。
#[derive(Debug, Clone)]
pub struct OAuthStageUpdate {
    pub step: &'static str,
    pub message: String,
    pub http_status: Option<i64>,
}

/// 账号存活性 / 套餐健康度检查结果（识别 Team 在岗、掉车降级 Free/Plus、封号等状态）。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct AccountHealthReport {
    /// healthy_team | dropped_free | banned | error
    pub status: &'static str,
    pub plan_type: Option<String>,
    pub workspace_id: Option<String>,
    pub detail: String,
}

/// 将底层协议错误归一化为前端可归类筛选与选择性重试的诊断码。
pub fn classify_sub2_error_code(err: &ProtocolError) -> &'static str {
    let msg_lc = err.to_string().to_ascii_lowercase();
    if msg_lc.contains("deactivated")
        || msg_lc.contains("banned")
        || msg_lc.contains("suspended")
        || msg_lc.contains("disabled")
        || msg_lc.contains("封禁")
    {
        return "account_banned";
    }
    match err {
        ProtocolError::Network { .. }
        | ProtocolError::CloudflareChallenge { .. }
        | ProtocolError::RateLimited => "proxy_network",
        ProtocolError::EmailVerificationRequired { .. } => "email_otp",
        ProtocolError::PhoneVerificationRequired => "phone_required",
        ProtocolError::InvalidCredentials { .. } | ProtocolError::NeedsTotp => {
            "invalid_credentials"
        }
        ProtocolError::PermissionDenied { .. } => "account_banned",
        _ => "oauth_failed",
    }
}

/// 判断该诊断码是否属于可自动恢复类失败（网络/代理抖动、接码超时等），便于前端「一键仅重跑可恢复失败」。
#[allow(dead_code)]
pub fn is_recoverable_sub2_error_code(code: Option<&str>) -> bool {
    matches!(code, Some("proxy_network" | "email_otp" | "oauth_failed"))
}

/// 按用户配置的导出模板参数动态重写单份 `sub2api-data` JSON（无需重登即可即时套用新并发/倍率/前缀/隐私/代理配置）。
pub fn apply_sub2_export_template(
    raw_json: &str,
    tpl: &Sub2ExportTemplate,
) -> Result<String, String> {
    let mut root: Value =
        serde_json::from_str(raw_json).map_err(|e| format!("解析 Sub2API JSON 失败: {e}"))?;

    let prefix = tpl.name_prefix.trim();
    let proxy_trimmed = tpl.proxy_url.trim();
    let mut proxy_name: Option<String> = None;

    if !proxy_trimmed.is_empty() {
        let name = "tsw-default-proxy".to_string();
        let proxy_obj = json!({
            "name": name,
            "url": proxy_trimmed,
        });
        root["proxies"] = json!([proxy_obj]);
        proxy_name = Some(name);
    }

    if let Some(accounts) = root.get_mut("accounts").and_then(Value::as_array_mut) {
        for acc in accounts {
            let email = acc
                .pointer("/credentials/email")
                .and_then(Value::as_str)
                .or_else(|| acc.pointer("/extra/email").and_then(Value::as_str))
                .unwrap_or("")
                .trim()
                .to_string();
            if !email.is_empty() {
                let effective_prefix = if prefix.is_empty() { "oauth---" } else { prefix };
                acc["name"] = json!(format!("{effective_prefix}{email}"));
            }
            acc["concurrency"] = json!(tpl.concurrency.clamp(1, 500));
            acc["priority"] = json!(tpl.priority.clamp(0, 100));
            acc["rate_multiplier"] = json!(tpl.rate_multiplier);
            if let Some(extra) = acc.get_mut("extra").and_then(Value::as_object_mut) {
                extra.insert("privacy_mode".into(), json!(tpl.privacy_mode));
            }
            if let Some(ref pname) = proxy_name {
                acc["proxy_name"] = json!(pname);
            }
            let parsed_groups: Vec<Value> = tpl
                .group_ids
                .split(|c: char| c == ',' || c == ' ' || c == ';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    if let Ok(num) = s.parse::<i64>() {
                        json!(num)
                    } else {
                        json!(s)
                    }
                })
                .collect();
            if !parsed_groups.is_empty() {
                acc["group_ids"] = Value::Array(parsed_groups);
            }
        }
    }

    root["exported_at"] = json!(Utc::now().to_rfc3339());
    serde_json::to_string_pretty(&root)
        .map(|s| format!("{s}\n"))
        .map_err(|e| format!("序列化 Sub2API JSON 失败: {e}"))
}

/// 合并多份 Sub2API JSON 并套用全局导出模板参数。
pub fn merge_sub2_bundles_with_template(
    raw_jsons: &[String],
    tpl: &Sub2ExportTemplate,
) -> Result<String, String> {
    let merged = merge_sub2_bundles(raw_jsons)?;
    apply_sub2_export_template(&merged, tpl)
}

/// 从已存 Sub2API JSON 中提取 `refresh_token`、`id_token` 与 `chatgpt_account_id`（用于 1 秒轻量续期）。
pub fn extract_stored_refresh_material(
    raw_json: &str,
) -> Option<(String, Option<String>, Option<String>)> {
    let root: Value = serde_json::from_str(raw_json).ok()?;
    let creds = root.pointer("/accounts/0/credentials")?;
    let refresh_token = creds
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let id_token = creds
        .get("id_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let account_id = creds
        .get("chatgpt_account_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some((refresh_token, id_token, account_id))
}

/// 1~2 秒轻量级 `refresh_token` 续期（无需重登、无需接码、无需走 PKCE 重定向）。
/// 若远端判定 `refresh_token` 已失效（HTTP 400/401 / `invalid_grant`），返回 `ProtocolError::SessionExpired` 由上层自动回退完整 PKCE 授权。
pub async fn refresh_codex_sub2<F, Fut>(
    http: &AccountHttp,
    fallback_email: &str,
    existing_sub2_json: &str,
    preferred_workspace_id: Option<&str>,
    mut on_stage: F,
) -> Result<Sub2OAuthResult, ProtocolError>
where
    F: FnMut(OAuthStageUpdate) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let Some((old_rt, old_id_token, old_ws_id)) =
        extract_stored_refresh_material(existing_sub2_json)
    else {
        return Err(ProtocolError::SessionExpired);
    };

    on_stage(OAuthStageUpdate {
        step: "exchange",
        message: "检测到已存 refresh_token，正在尝试轻量秒级续期（POST /oauth/token）".into(),
        http_status: None,
    })
    .await;

    let form_body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "refresh_token")
        .append_pair("client_id", CODEX_CLIENT_ID)
        .append_pair("refresh_token", &old_rt)
        .finish();

    let token_url = format!("{OFFICIAL_AUTH_BASE}/oauth/token");
    let token_headers = [
        ("User-Agent", BROWSER_AUTH_UA),
        ("Accept", "application/json"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("Content-Type", "application/x-www-form-urlencoded"),
    ];
    let (tok_status, _, tok_text) = http
        .send_resilient(
            http::Method::POST,
            &token_url,
            &token_headers,
            Some(&form_body),
            2,
        )
        .await?;

    if tok_status == 429 {
        return Err(ProtocolError::RateLimited);
    }

    let tok_json: Value = serde_json::from_str(&tok_text).map_err(|_| ProtocolError::Other {
        code: "oauth_refresh_non_json",
        http_status: Some(tok_status),
        message: format!("OAuth 续期接口返回非 JSON (HTTP {tok_status})"),
    })?;

    if tok_status >= 400 {
        let err_code = tok_json
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let err_desc = tok_json
            .get("error_description")
            .and_then(Value::as_str)
            .unwrap_or("");
        let combined = format!("{err_code} {err_desc}").to_ascii_lowercase();
        if combined.contains("deactivated")
            || combined.contains("suspended")
            || combined.contains("banned")
        {
            return Err(ProtocolError::PermissionDenied {
                http_status: Some(tok_status),
                detail: format!("账号已被封禁或停用: {err_desc}"),
            });
        }
        if matches!(tok_status, 400 | 401 | 403)
            || combined.contains("invalid_grant")
            || combined.contains("expired")
            || combined.contains("revoked")
        {
            return Err(ProtocolError::SessionExpired);
        }
        return Err(ProtocolError::Other {
            code: "oauth_refresh_failed",
            http_status: Some(tok_status),
            message: format!("refresh_token 续期失败 (HTTP {tok_status}): {err_desc}"),
        });
    }

    let access_token = tok_json
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(ProtocolError::SessionExpired)?;
    let refresh_token = tok_json
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&old_rt);
    let id_token = tok_json
        .get("id_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or(old_id_token.as_deref())
        .ok_or(ProtocolError::SessionExpired)?;
    let expires_in = tok_json.get("expires_in").and_then(Value::as_i64);
    let selected_ws = preferred_workspace_id.or(old_ws_id.as_deref());

    build_sub2_export_json(
        fallback_email,
        access_token,
        refresh_token,
        id_token,
        expires_in,
        selected_ws,
    )
}

/// 纯协议账号存活性 / 套餐健康度体检（识别 Team 正常在岗 / 掉车降级 Free / 封号停用）。
pub async fn inspect_account_health(
    http: &AccountHttp,
    session: &StoredPersonalSession,
    expected_workspace_id: Option<&str>,
) -> Result<AccountHealthReport, ProtocolError> {
    http.seed_session_cookies(session);
    let url = format!(
        "{OFFICIAL_CHAT_BASE}/backend-api/accounts/check/v4-2023-04-27?timezone_offset_min=-480"
    );
    let auth = format!("Bearer {}", session.access_token);
    let referer = format!("{OFFICIAL_CHAT_BASE}/");
    let headers = [
        ("Accept", "application/json"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("Authorization", auth.as_str()),
        ("oai-device-id", session.device_id.as_str()),
        ("oai-language", BROWSER_OAI_LANG),
        ("Referer", referer.as_str()),
        ("User-Agent", BROWSER_AUTH_UA),
    ];

    let (status, _, body) = http
        .send_resilient(http::Method::GET, &url, &headers, None, 2)
        .await?;

    let body_lc = body.to_ascii_lowercase();
    if body_lc.contains("account_deactivated")
        || body_lc.contains("your openai account has been deactivated")
        || body_lc.contains("account_suspended")
    {
        return Ok(AccountHealthReport {
            status: "banned",
            plan_type: None,
            workspace_id: None,
            detail: "OpenAI 返回账号已停用 / 封禁（account_deactivated）".into(),
        });
    }
    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if status == 403 {
        return Ok(AccountHealthReport {
            status: "banned",
            plan_type: None,
            workspace_id: None,
            detail: "账号访问被拒绝 (HTTP 403，疑似封禁或受限)".into(),
        });
    }
    if status != 200 {
        return Err(ProtocolError::Other {
            code: "health_check_http_error",
            http_status: Some(status),
            message: format!("账号体检接口返回异常 HTTP {status}"),
        });
    }

    Ok(parse_account_health_response(&body, expected_workspace_id))
}

pub fn parse_account_health_response(
    body: &str,
    expected_workspace_id: Option<&str>,
) -> AccountHealthReport {
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        return AccountHealthReport {
            status: "error",
            plan_type: None,
            workspace_id: None,
            detail: "体检响应不是合法 JSON".into(),
        };
    };

    let Some(accounts) = root.get("accounts").and_then(Value::as_object) else {
        return AccountHealthReport {
            status: "error",
            plan_type: None,
            workspace_id: None,
            detail: "体检响应缺少 accounts 字段".into(),
        };
    };

    let mut matched_team_ws: Option<(String, String)> = None;
    let mut any_team_ws: Option<(String, String)> = None;
    let mut personal_plan: Option<String> = None;
    let mut all_deactivated = true;
    let mut saw_any_account = false;

    for entry in accounts.values() {
        let Some(acc) = entry.get("account") else {
            continue;
        };
        saw_any_account = true;
        let is_deactivated = acc
            .get("is_deactivated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !is_deactivated {
            all_deactivated = false;
        }
        let structure = acc
            .get("structure")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let plan = acc
            .get("plan_type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let acc_id = acc
            .get("account_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();

        let has_active_sub = entry
            .pointer("/entitlement/has_active_subscription")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        if structure == "workspace"
            || matches!(plan.as_str(), "team" | "business" | "enterprise" | "edu")
        {
            if !is_deactivated && has_active_sub && !acc_id.is_empty() {
                if expected_workspace_id
                    .is_some_and(|exp| exp.eq_ignore_ascii_case(&acc_id))
                {
                    matched_team_ws = Some((acc_id.clone(), plan.clone()));
                }
                if any_team_ws.is_none() {
                    any_team_ws = Some((acc_id, if plan.is_empty() { "team".into() } else { plan }));
                }
            }
        } else if !is_deactivated && !plan.is_empty() && personal_plan.is_none() {
            personal_plan = Some(plan);
        }
    }

    if saw_any_account && all_deactivated {
        return AccountHealthReport {
            status: "banned",
            plan_type: None,
            workspace_id: None,
            detail: "所有关联账号均处于 deactivated 封禁状态".into(),
        };
    }

    if let Some((ws_id, plan)) = matched_team_ws.or(any_team_ws) {
        return AccountHealthReport {
            status: "healthy_team",
            plan_type: Some(plan),
            workspace_id: Some(ws_id.clone()),
            detail: format!("Team 空间正常在岗（空间 {ws_id}）"),
        };
    }

    let plan_label = personal_plan.clone().unwrap_or_else(|| "free".into());
    AccountHealthReport {
        status: "dropped_free",
        plan_type: Some(plan_label.clone()),
        workspace_id: None,
        detail: format!("未检测到有效 Team 空间，当前仅剩个人套餐（{plan_label}），疑似已掉车/被移除"),
    }
}

/// 一键直推合并后的 `sub2api-data` JSON 到用户自建 Sub2API 站点（自动探测常见导入路径并携带管理员 Token）。
pub async fn push_bundle_to_sub2api(
    base_url: &str,
    admin_token: Option<&str>,
    bundle_json: &str,
) -> Result<(String, String), String> {
    let clean_base = base_url.trim().trim_end_matches('/');
    if clean_base.is_empty() {
        return Err("请先在「代理与设置 → Sub2 模板与直推」中配置 Sub2API 站点地址".into());
    }

    let client = wreq::Client::builder()
        .timeout(std::time::Duration::from_secs(25))
        .build()
        .map_err(|e| format!("初始化直推 HTTP 客户端失败: {e}"))?;

    // 如果用户直接填了完整导入接口路径则直接推送；否则按 Sub2API 官方与常见路由顺序探测
    let endpoints: Vec<String> = if clean_base.contains("/import") || clean_base.contains("/data") {
        vec![clean_base.to_string()]
    } else {
        vec![
            format!("{clean_base}/api/v1/admin/accounts/data"),
            format!("{clean_base}/api/v1/admin/accounts/import"),
            format!("{clean_base}/api/v1/admin/data/import"),
            format!("{clean_base}/api/admin/accounts/import"),
        ]
    };

    let mut last_err = String::new();
    for endpoint in endpoints {
        let mut req = client
            .post(&endpoint)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .body(bundle_json.to_string());
        if let Some(tok) = admin_token.map(str::trim).filter(|s| !s.is_empty()) {
            let bearer = if tok.to_ascii_lowercase().starts_with("bearer ") {
                tok.to_string()
            } else {
                format!("Bearer {tok}")
            };
            req = req
                .header("Authorization", bearer)
                .header("X-API-Key", tok);
        }

        match req.send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                if (200..300).contains(&status) {
                    let msg = serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| {
                            v.get("message")
                                .or_else(|| v.get("msg"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .unwrap_or_else(|| format!("Sub2API 已接受导入 (HTTP {status})"));
                    return Ok((endpoint, msg));
                }
                if status == 404 || status == 405 {
                    last_err = format!("{endpoint} 返回 HTTP {status}");
                    continue;
                }
                let snippet: String = text.trim().chars().take(180).collect();
                return Err(format!("Sub2API 直推失败 (HTTP {status} @ {endpoint}): {snippet}"));
            }
            Err(err) => {
                return Err(format!("连接 Sub2API 站点失败 ({endpoint}): {err}"));
            }
        }
    }

    Err(format!(
        "未能匹配到 Sub2API 导入接口（可直接在设置里填写完整导入 URL）。最后响应：{last_err}"
    ))
}

/// 一键测通 Sub2API 站点连通性与管理员 Token 鉴权状态。
pub async fn test_sub2api_connection(
    base_url: &str,
    admin_token: Option<&str>,
) -> Result<(String, i64, String), String> {
    let clean_base = base_url.trim().trim_end_matches('/');
    if clean_base.is_empty() {
        return Err("请先填写 Sub2API 站点地址".into());
    }
    if !clean_base.starts_with("http://") && !clean_base.starts_with("https://") {
        return Err("Sub2API 站点地址需以 http:// 或 https:// 开头".into());
    }

    let client = wreq::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;

    // 提取站点根路径以探测管理鉴权与健康接口
    let root = url::Url::parse(clean_base)
        .ok()
        .and_then(|u| {
            let host = u.host_str()?;
            let port = u.port().map(|p| format!(":{p}")).unwrap_or_default();
            Some(format!("{}://{}{}", u.scheme(), host, port))
        })
        .unwrap_or_else(|| clean_base.to_string());

    let probes = vec![
        format!("{root}/api/v1/admin/accounts?page=1&page_size=1"),
        format!("{root}/api/v1/admin/groups"),
        format!("{root}/api/v1/health"),
        format!("{root}/health"),
        clean_base.to_string(),
    ];

    let started = std::time::Instant::now();
    let mut last_status = 0u16;
    let mut last_endpoint = clean_base.to_string();

    for endpoint in probes {
        let mut req = client
            .get(&endpoint)
            .header("Accept", "application/json");
        if let Some(tok) = admin_token.map(str::trim).filter(|s| !s.is_empty()) {
            let bearer = if tok.to_ascii_lowercase().starts_with("bearer ") {
                tok.to_string()
            } else {
                format!("Bearer {tok}")
            };
            req = req
                .header("Authorization", bearer)
                .header("X-API-Key", tok);
        }

        match req.send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let latency = started.elapsed().as_millis() as i64;
                last_status = status;
                last_endpoint = endpoint.clone();
                if (200..300).contains(&status) {
                    let msg = if endpoint.contains("/admin/") {
                        format!("连接与管理员鉴权均通过 (HTTP {status} · {latency}ms)")
                    } else {
                        format!("站点连通正常 (HTTP {status} · {latency}ms)")
                    };
                    return Ok((endpoint, latency, msg));
                }
                if status == 401 || status == 403 {
                    return Err(format!(
                        "站点可达但管理员 Token 鉴权未通过 (HTTP {status} @ {endpoint})，请检查 Token 是否正确"
                    ));
                }
                if status == 404 || status == 405 {
                    continue;
                }
            }
            Err(err) => {
                return Err(format!("无法连接 Sub2API 站点 ({endpoint}): {err}"));
            }
        }
    }

    Err(format!(
        "探测未返回 200（最后状态 HTTP {last_status} @ {last_endpoint}），请确认站点地址是否正确"
    ))
}

/// 纯协议 Codex OAuth 授权产物（含可直接导入 Sub2API 的完整 `sub2api-data` v1 JSON）。
#[derive(Debug, Clone)]
pub struct Sub2OAuthResult {
    pub sub2_json: String,
    pub email: String,
    pub workspace_id: Option<String>,
    pub plan_type: Option<String>,
    pub expires_at: Option<String>,
}

struct PkceParams {
    verifier: String,
    challenge: String,
    state: String,
}

fn generate_pkce() -> PkceParams {
    let mut verifier_bytes = [0u8; 48];
    let mut state_bytes = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut verifier_bytes);
    rand::thread_rng().fill_bytes(&mut state_bytes);

    let verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);
    let digest = Sha256::digest(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(digest);
    let state = URL_SAFE_NO_PAD.encode(state_bytes);
    PkceParams {
        verifier,
        challenge,
        state,
    }
}

pub fn build_codex_authorize_url(challenge: &str, state: &str) -> String {
    let mut url = Url::parse(&format!("{OFFICIAL_AUTH_BASE}/oauth/authorize"))
        .expect("static oauth authorize URL is valid");
    url.query_pairs_mut()
        .append_pair("client_id", CODEX_CLIENT_ID)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("codex_cli_simplified_flow", "true")
        .append_pair("id_token_add_organizations", "true")
        .append_pair("redirect_uri", CODEX_REDIRECT_URI)
        .append_pair("response_type", "code")
        .append_pair("scope", CODEX_SCOPE)
        .append_pair("state", state);
    url.to_string()
}

fn is_local_callback(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("");
    matches!(host, "localhost" | "127.0.0.1") && parsed.path().starts_with("/auth/callback")
}

fn is_auth_login_page(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    if parsed.host_str() != Some("auth.openai.com") {
        return false;
    }
    let path = parsed.path().to_ascii_lowercase();
    path == "/log-in"
        || path.starts_with("/log-in/")
        || path == "/login"
        || path.starts_with("/u/login")
}

enum FollowOutcome {
    Callback(String),
    Landed {
        final_url: String,
        status: u16,
        body: String,
    },
}

async fn follow_until_callback(
    http: &AccountHttp,
    start_url: &str,
    initial_referer: Option<&str>,
) -> Result<FollowOutcome, ProtocolError> {
    let mut current = start_url.to_string();
    let mut referer = initial_referer.map(str::to_string);

    for _ in 0..MAX_OAUTH_HOPS {
        if is_local_callback(&current) {
            return Ok(FollowOutcome::Callback(current));
        }

        let mut headers = vec![
            ("User-Agent", BROWSER_AUTH_UA),
            (
                "Accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
            ),
            ("Accept-Language", BROWSER_ACCEPT_LANG),
        ];
        if let Some(ref r) = referer {
            headers.push(("Referer", r.as_str()));
        }

        let (status, resp_headers, body) = http
            .send_resilient(http::Method::GET, &current, &headers, None, 3)
            .await?;

        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = resp_headers
                .get(http::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let next = resolve_redirect_url(&current, loc)?;
                if is_local_callback(&next) {
                    return Ok(FollowOutcome::Callback(next));
                }
                referer = Some(current);
                current = next;
                continue;
            }
        }

        if status == 401 {
            return Err(ProtocolError::SessionExpired);
        }
        if status >= 400 {
            let compact: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
            let preview: String = compact.chars().take(180).collect();
            return Err(ProtocolError::Other {
                code: "oauth_authorize_http_error",
                http_status: Some(status),
                message: format!("Codex OAuth 授权页返回 HTTP {status}: {preview}"),
            });
        }

        return Ok(FollowOutcome::Landed {
            final_url: current,
            status,
            body,
        });
    }

    Err(ProtocolError::Other {
        code: "oauth_redirect_limit",
        http_status: None,
        message: "Codex OAuth 重定向次数超过上限，未收到本地回调 code".into(),
    })
}

fn resolve_redirect_url(base_url: &str, location: &str) -> Result<String, ProtocolError> {
    if location.starts_with("http://") || location.starts_with("https://") {
        return Ok(location.to_string());
    }
    let base = Url::parse(base_url).map_err(|e| ProtocolError::Other {
        code: "invalid_redirect_base",
        http_status: None,
        message: format!("解析 OAuth 跳转基址失败: {e}"),
    })?;
    base.join(location)
        .map(|u| u.to_string())
        .map_err(|e| ProtocolError::Other {
            code: "invalid_redirect_target",
            http_status: None,
            message: format!("解析 OAuth 跳转目标失败: {e}"),
        })
}

async fn post_auth_json(
    http: &AccountHttp,
    path: &str,
    payload: &Value,
    referer: &str,
) -> Result<(u16, Value), ProtocolError> {
    let url = format!("{OFFICIAL_AUTH_BASE}{path}");
    let invocation_id = Uuid::new_v4().to_string();
    let body_str = payload.to_string();
    let headers = [
        ("User-Agent", BROWSER_AUTH_UA),
        ("Accept", "application/json"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("Content-Type", "application/json"),
        ("Origin", OFFICIAL_AUTH_BASE),
        ("Referer", referer),
        ("x-access-flow-invocation-id", invocation_id.as_str()),
        ("sec-fetch-site", "same-origin"),
        ("sec-fetch-mode", "cors"),
        ("sec-fetch-dest", "empty"),
        ("priority", "u=1, i"),
    ];

    let (status, _, text) = http
        .send_resilient(http::Method::POST, &url, &headers, Some(&body_str), 2)
        .await?;

    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if status >= 400 {
        let compact: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let preview: String = compact.chars().take(180).collect();
        return Err(ProtocolError::Other {
            code: "oauth_step_rejected",
            http_status: Some(status),
            message: format!("POST {path} 返回 HTTP {status}: {preview}"),
        });
    }

    let json_val: Value = serde_json::from_str(&text).map_err(|e| ProtocolError::Other {
        code: "oauth_step_invalid_json",
        http_status: Some(status),
        message: format!("POST {path} 返回非 JSON 响应: {e}"),
    })?;
    Ok((status, json_val))
}

/// 从 choose-an-account HTML 页面中提取首个 `us_...` 账号会话 ID（兼容 `toSub2` 全部 5 种页面嵌入格式）。
pub fn extract_first_session_id(html: &str) -> Option<String> {
    let decoded = html
        .replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&amp;", "&")
        .replace("\\\"", "\"");

    let patterns = [
        r#""session_id"\s*:\s*"(us_[A-Za-z0-9_-]{8,})""#,
        r#"name="session_id"[^>]+value="(us_[A-Za-z0-9_-]{8,})""#,
        r#"value="(us_[A-Za-z0-9_-]{8,})"[^>]+name="session_id""#,
        r"\b(us_[A-Za-z0-9_-]{10,})\b",
    ];

    for pat in patterns {
        if let Ok(re) = Regex::new(pat) {
            if let Some(caps) = re.captures(&decoded) {
                if let Some(m) = caps.get(1) {
                    return Some(m.as_str().to_string());
                }
            }
        }
    }
    None
}

fn get_continue_url(val: &Value) -> Option<String> {
    val.get("continue_url")
        .and_then(Value::as_str)
        .or_else(|| {
            val.get("page")
                .and_then(|p| p.get("payload"))
                .and_then(|p| p.get("url"))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn is_phone_binding_required(val: &Value) -> bool {
    if val
        .get("page")
        .and_then(|p| p.get("type"))
        .and_then(Value::as_str)
        == Some("add_phone")
    {
        return true;
    }
    if let Some(url) = get_continue_url(val) {
        if let Ok(parsed) = Url::parse(&url) {
            if parsed.path() == "/add-phone" {
                return true;
            }
        } else if url.contains("/add-phone") {
            return true;
        }
    }
    false
}

/// 按优先级从 `oai-client-auth-session.workspaces` 选择目标空间 ID：
/// 1. 精确匹配传入的 `preferred_workspace_id`（该子号当前所属 Team 空间）；
/// 2. 优先 `kind == "organization"`（Team / Enterprise 组织空间）；
/// 3. 回退首个可用空间。
pub fn pick_workspace_id(payload: &Value, preferred_workspace_id: Option<&str>) -> Option<String> {
    let workspaces = payload
        .get("oai-client-auth-session")
        .and_then(|s| s.get("workspaces"))
        .and_then(Value::as_array)?;

    if workspaces.is_empty() {
        return None;
    }

    if let Some(pref) = preferred_workspace_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(hit) = workspaces.iter().find(|w| {
            w.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id.eq_ignore_ascii_case(pref))
        }) {
            return hit.get("id").and_then(Value::as_str).map(str::to_string);
        }
    }

    if let Some(org) = workspaces.iter().find(|w| {
        w.get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| k.eq_ignore_ascii_case("organization"))
            && w.get("id").and_then(Value::as_str).is_some_and(|id| !id.is_empty())
    }) {
        return org.get("id").and_then(Value::as_str).map(str::to_string);
    }

    workspaces
        .iter()
        .find_map(|w| w.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()))
        .map(str::to_string)
}

fn decode_jwt_payload(jwt: &str) -> Option<Value> {
    let part = jwt.trim().split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(part)
        .or_else(|_| {
            // 兼容带 padding 的非标准 base64url
            let mut padded = part.replace('-', "+").replace('_', "/");
            while padded.len() % 4 != 0 {
                padded.push('=');
            }
            STANDARD.decode(padded)
        })
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// 组装 100% 兼容 `poxiao33/toSub2` 与 Sub2API v1 导入校验的标准 JSON 文档。
pub fn build_sub2_export_json(
    fallback_email: &str,
    access_token: &str,
    refresh_token: &str,
    id_token: &str,
    expires_in: Option<i64>,
    selected_workspace_id: Option<&str>,
) -> Result<Sub2OAuthResult, ProtocolError> {
    let id_claims = decode_jwt_payload(id_token).unwrap_or_else(|| json!({}));
    let at_claims = decode_jwt_payload(access_token).unwrap_or_else(|| json!({}));

    let id_auth = id_claims
        .get("https://api.openai.com/auth")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let at_auth = at_claims
        .get("https://api.openai.com/auth")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let email = id_claims
        .get("email")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback_email)
        .trim()
        .to_string();

    // Team 空间优先从 JWT `https://api.openai.com/auth.chatgpt_account_id` 提取真实空间 ID，再回退已选空间或 sid
    let chatgpt_account_id = at_auth
        .get("chatgpt_account_id")
        .and_then(Value::as_str)
        .or_else(|| id_auth.get("chatgpt_account_id").and_then(Value::as_str))
        .or(selected_workspace_id)
        .or_else(|| id_claims.get("sid").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string();

    let chatgpt_user_id = id_auth
        .get("chatgpt_user_id")
        .and_then(Value::as_str)
        .or_else(|| id_auth.get("user_id").and_then(Value::as_str))
        .or_else(|| at_auth.get("chatgpt_user_id").and_then(Value::as_str))
        .or_else(|| id_claims.get("sub").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string();

    let organization_id = id_auth
        .get("organizations")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|o| o.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let plan_type = at_auth
        .get("chatgpt_plan_type")
        .and_then(Value::as_str)
        .or_else(|| id_auth.get("chatgpt_plan_type").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let now_ts = Utc::now().timestamp();
    let expires_at_unix = at_claims
        .get("exp")
        .and_then(Value::as_i64)
        .or_else(|| expires_in.filter(|v| *v > 0).map(|v| now_ts + v));

    let expires_at_iso = expires_at_unix
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.to_rfc3339());

    let account_name = format!("oauth---{email}");

    let mut credentials = serde_json::Map::new();
    credentials.insert("access_token".into(), json!(access_token));
    credentials.insert("refresh_token".into(), json!(refresh_token));
    credentials.insert("id_token".into(), json!(id_token));
    credentials.insert("chatgpt_account_id".into(), json!(chatgpt_account_id));
    credentials.insert("chatgpt_user_id".into(), json!(chatgpt_user_id));
    credentials.insert("client_id".into(), json!(CODEX_CLIENT_ID));
    credentials.insert("email".into(), json!(email));
    credentials.insert("token_type".into(), json!("Bearer"));
    if let Some(exp) = expires_at_unix {
        credentials.insert("expires_at".into(), json!(exp));
    }
    if !organization_id.is_empty() {
        credentials.insert("organization_id".into(), json!(organization_id));
    }
    if let Some(ref pt) = plan_type {
        credentials.insert("plan_type".into(), json!(pt));
    }

    let mut account = serde_json::Map::new();
    account.insert("name".into(), json!(account_name));
    account.insert("platform".into(), json!("openai"));
    account.insert("type".into(), json!("oauth"));
    if let Some(ref pt) = plan_type {
        account.insert("plan_type".into(), json!(pt));
    }
    account.insert("credentials".into(), Value::Object(credentials));
    account.insert(
        "extra".into(),
        json!({
            "account_id": chatgpt_account_id,
            "chatgpt_account_id": chatgpt_account_id,
            "chatgpt_user_id": chatgpt_user_id,
            "client_id": CODEX_CLIENT_ID,
            "email": email,
            "openai_long_context_billing_enabled": false,
            "openai_oauth_responses_websockets_v2_enabled": false,
            "openai_oauth_responses_websockets_v2_mode": "off",
            "privacy_mode": "training_off"
        }),
    );
    account.insert("concurrency".into(), json!(10));
    account.insert("priority".into(), json!(1));
    account.insert("rate_multiplier".into(), json!(1));
    account.insert("auto_pause_on_expired".into(), json!(true));

    let envelope = json!({
        "type": "sub2api-data",
        "version": 1,
        "exported_at": Utc::now().to_rfc3339(),
        "proxies": [],
        "accounts": [Value::Object(account)],
    });

    let sub2_json = serde_json::to_string_pretty(&envelope).map_err(|e| ProtocolError::Other {
        code: "sub2_serialize_failed",
        http_status: None,
        message: format!("序列化 Sub2API JSON 失败: {e}"),
    })?;

    Ok(Sub2OAuthResult {
        sub2_json: format!("{sub2_json}\n"),
        email,
        workspace_id: if chatgpt_account_id.is_empty() {
            None
        } else {
            Some(chatgpt_account_id)
        },
        plan_type,
        expires_at: expires_at_iso,
    })
}

/// 将多个单号已保存的 `sub2api-data` JSON 合并为一份批量导入文件（参考 `toSub2` `downloadBatchResult`）。
pub fn merge_sub2_bundles(raw_jsons: &[String]) -> Result<String, String> {
    let mut accounts: Vec<Value> = Vec::new();
    let mut proxies: Vec<Value> = Vec::new();

    for raw in raw_jsons {
        let parsed: Value =
            serde_json::from_str(raw).map_err(|e| format!("解析已存 Sub2API JSON 失败: {e}"))?;
        if let Some(arr) = parsed.get("accounts").and_then(Value::as_array) {
            accounts.extend(arr.iter().cloned());
        }
        if let Some(arr) = parsed.get("proxies").and_then(Value::as_array) {
            for p in arr {
                if !proxies.contains(p) {
                    proxies.push(p.clone());
                }
            }
        }
    }

    let merged = json!({
        "type": "sub2api-data",
        "version": 1,
        "exported_at": Utc::now().to_rfc3339(),
        "proxies": proxies,
        "accounts": accounts,
    });

    serde_json::to_string_pretty(&merged)
        .map(|s| format!("{s}\n"))
        .map_err(|e| format!("生成批量 Sub2API JSON 失败: {e}"))
}

/// 100% 纯协议执行 Codex PKCE OAuth 授权并生成 Sub2API v1 JSON（参考 `poxiao33/toSub2`）：
/// 1. 注入已登录会话 Cookie → 发起 `/oauth/authorize` PKCE S256 授权；
/// 2. 如到达选号页（`/choose-an-account`），提取 `us_...` 执行 `POST /api/accounts/session/select`；
/// 3. 如返回可选空间列表，优先绑定目标 Team 空间（`POST /api/accounts/workspace/select`）；
/// 4. 捕获本地回调 `http://localhost:1455/auth/callback?code=...&state=...`；
/// 5. 执行 `POST /oauth/token` 换取 `access_token / refresh_token / id_token` 并封装标准 `sub2api-data` JSON。
pub async fn authorize_codex_sub2<F, Fut>(
    http: &AccountHttp,
    session: &StoredPersonalSession,
    fallback_email: &str,
    preferred_workspace_id: Option<&str>,
    mut on_stage: F,
) -> Result<Sub2OAuthResult, ProtocolError>
where
    F: FnMut(OAuthStageUpdate) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    http.seed_session_cookies(session);
    let pkce = generate_pkce();
    let auth_url = build_codex_authorize_url(&pkce.challenge, &pkce.state);

    on_stage(OAuthStageUpdate {
        step: "authorize",
        message: "正在发起 Codex OAuth PKCE 授权请求（/oauth/authorize）".into(),
        http_status: None,
    })
    .await;

    let mut selected_workspace_id = preferred_workspace_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let callback_url = match follow_until_callback(http, &auth_url, None).await? {
        FollowOutcome::Callback(cb) => cb,
        FollowOutcome::Landed {
            final_url,
            status,
            body,
        } => {
            if is_auth_login_page(&final_url) {
                return Err(ProtocolError::SessionExpired);
            }
            if final_url.contains("/add-phone") {
                return Err(ProtocolError::PhoneVerificationRequired);
            }

            let session_id = extract_first_session_id(&body).ok_or_else(|| {
                if body.to_ascii_lowercase().contains("log in")
                    || body.to_ascii_lowercase().contains("sign in")
                {
                    ProtocolError::SessionExpired
                } else {
                    ProtocolError::Other {
                        code: "oauth_session_id_missing",
                        http_status: Some(status),
                        message: format!(
                            "Codex 授权页未找到账号会话 ID（落点：{final_url}），请重试或检查账号风控状态"
                        ),
                    }
                }
            })?;

            on_stage(OAuthStageUpdate {
                step: "authorize",
                message: "已识别账号授权会话，正在提交选号确认（session/select）".into(),
                http_status: Some(i64::from(status)),
            })
            .await;

            let (sel_status, mut current) = post_auth_json(
                http,
                "/api/accounts/session/select",
                &json!({ "session_id": session_id }),
                &final_url,
            )
            .await?;

            if is_phone_binding_required(&current) {
                return Err(ProtocolError::PhoneVerificationRequired);
            }

            if let Some(ws_id) = pick_workspace_id(&current, preferred_workspace_id) {
                selected_workspace_id = Some(ws_id.clone());
                on_stage(OAuthStageUpdate {
                    step: "workspace",
                    message: format!("正在绑定授权空间（workspace/select: {ws_id}）"),
                    http_status: Some(i64::from(sel_status)),
                })
                .await;

                let consent_referer = get_continue_url(&current)
                    .unwrap_or_else(|| format!("{OFFICIAL_AUTH_BASE}/sign-in-with-chatgpt/codex/consent"));
                let (_, ws_resp) = post_auth_json(
                    http,
                    "/api/accounts/workspace/select",
                    &json!({ "workspace_id": ws_id }),
                    &consent_referer,
                )
                .await?;
                current = ws_resp;
            }

            let next_url = get_continue_url(&current).ok_or_else(|| ProtocolError::Other {
                code: "oauth_continue_missing",
                http_status: None,
                message: "Codex 授权选择步骤未返回 continue_url，请重试".into(),
            })?;

            if is_local_callback(&next_url) {
                next_url
            } else {
                let abs = resolve_redirect_url(OFFICIAL_AUTH_BASE, &next_url)?;
                match follow_until_callback(http, &abs, Some(&final_url)).await? {
                    FollowOutcome::Callback(cb) => cb,
                    FollowOutcome::Landed {
                        final_url: landed,
                        status: landed_status,
                        ..
                    } => {
                        if landed.contains("/add-phone") {
                            return Err(ProtocolError::PhoneVerificationRequired);
                        }
                        if is_auth_login_page(&landed) {
                            return Err(ProtocolError::SessionExpired);
                        }
                        return Err(ProtocolError::Other {
                            code: "oauth_callback_not_reached",
                            http_status: Some(landed_status),
                            message: format!("授权跳转未到达回调地址（当前停留在 {landed}）"),
                        });
                    }
                }
            }
        }
    };

    let parsed_cb = Url::parse(&callback_url).map_err(|e| ProtocolError::Other {
        code: "oauth_callback_invalid",
        http_status: None,
        message: format!("回调 URL 格式无效: {e}"),
    })?;

    let mut code = None;
    let mut returned_state = None;
    let mut cb_error = None;
    for (k, v) in parsed_cb.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => returned_state = Some(v.into_owned()),
            "error_description" | "error" => {
                if cb_error.is_none() {
                    cb_error = Some(v.into_owned());
                }
            }
            _ => {}
        }
    }

    if let Some(err) = cb_error {
        return Err(ProtocolError::Other {
            code: "oauth_callback_error",
            http_status: None,
            message: format!("OpenAI 授权回调返回错误: {err}"),
        });
    }

    let code = code
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ProtocolError::Other {
            code: "oauth_code_missing",
            http_status: None,
            message: "Codex 授权回调中缺少 authorization code".into(),
        })?;

    if let Some(st) = returned_state {
        if st != pkce.state {
            return Err(ProtocolError::Other {
                code: "oauth_state_mismatch",
                http_status: None,
                message: "Codex 授权回调 state 校验不匹配".into(),
            });
        }
    }

    on_stage(OAuthStageUpdate {
        step: "exchange",
        message: "已捕获授权回调 code，正在向 /oauth/token 换取 Sub2API 凭据".into(),
        http_status: Some(200),
    })
    .await;

    let form_body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("client_id", CODEX_CLIENT_ID)
        .append_pair("code", &code)
        .append_pair("redirect_uri", CODEX_REDIRECT_URI)
        .append_pair("code_verifier", &pkce.verifier)
        .finish();

    let token_url = format!("{OFFICIAL_AUTH_BASE}/oauth/token");
    let token_headers = [
        ("User-Agent", BROWSER_AUTH_UA),
        ("Accept", "application/json"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("Content-Type", "application/x-www-form-urlencoded"),
    ];
    let (tok_status, _, tok_text) = http
        .send_resilient(
            http::Method::POST,
            &token_url,
            &token_headers,
            Some(&form_body),
            2,
        )
        .await?;

    let tok_json: Value = serde_json::from_str(&tok_text).map_err(|_| ProtocolError::Other {
        code: "oauth_token_non_json",
        http_status: Some(tok_status),
        message: format!("OAuth 换取 Token 接口返回非 JSON (HTTP {tok_status})"),
    })?;

    if tok_status >= 400 {
        let msg = tok_json
            .get("error_description")
            .and_then(Value::as_str)
            .or_else(|| tok_json.get("error").and_then(Value::as_str))
            .unwrap_or("换取 OAuth Token 被拒绝");
        return Err(ProtocolError::Other {
            code: "oauth_token_failed",
            http_status: Some(tok_status),
            message: format!("OAuth Token 换取失败 (HTTP {tok_status}): {msg}"),
        });
    }

    let access_token = tok_json
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtocolError::Other {
            code: "oauth_missing_access_token",
            http_status: Some(tok_status),
            message: "Token 响应缺少 access_token".into(),
        })?;
    let refresh_token = tok_json
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtocolError::Other {
            code: "oauth_missing_refresh_token",
            http_status: Some(tok_status),
            message: "Token 响应缺少 refresh_token".into(),
        })?;
    let id_token = tok_json
        .get("id_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtocolError::Other {
            code: "oauth_missing_id_token",
            http_status: Some(tok_status),
            message: "Token 响应缺少 id_token".into(),
        })?;
    let expires_in = tok_json.get("expires_in").and_then(Value::as_i64);

    build_sub2_export_json(
        fallback_email,
        access_token,
        refresh_token,
        id_token,
        expires_in,
        selected_workspace_id.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_jwt(payload: Value) -> String {
        let h = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let p = URL_SAFE_NO_PAD.encode(payload.to_string().as_bytes());
        format!("{h}.{p}.sig")
    }

    #[test]
    fn extracts_session_id_and_picks_preferred_team_workspace() {
        let html = r#"<script>window.__DATA__ = {"session_id": "us_AbCdEf1234567890"};</script>"#;
        assert_eq!(
            extract_first_session_id(html).as_deref(),
            Some("us_AbCdEf1234567890")
        );

        let payload = json!({
            "oai-client-auth-session": {
                "workspaces": [
                    { "id": "personal-1", "kind": "personal" },
                    { "id": "team-ws-2", "kind": "organization" },
                    { "id": "team-ws-3", "kind": "organization" }
                ]
            }
        });
        assert_eq!(
            pick_workspace_id(&payload, Some("team-ws-3")).as_deref(),
            Some("team-ws-3")
        );
        assert_eq!(
            pick_workspace_id(&payload, None).as_deref(),
            Some("team-ws-2")
        );
    }

    #[test]
    fn builds_and_merges_valid_sub2api_v1_json() {
        let at = fake_jwt(json!({
            "exp": 1893456000,
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "ws-team-999",
                "chatgpt_plan_type": "team",
                "chatgpt_user_id": "user-xyz"
            }
        }));
        let id = fake_jwt(json!({
            "email": "child1@example.com",
            "sub": "auth0|123",
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "ws-team-999",
                "chatgpt_user_id": "user-xyz",
                "chatgpt_plan_type": "team",
                "organizations": [{ "id": "org-abc" }]
            }
        }));

        let built = build_sub2_export_json(
            "child1@example.com",
            &at,
            "rt_demo_1",
            &id,
            Some(86400),
            Some("ws-team-999"),
        )
        .unwrap();

        assert_eq!(built.workspace_id.as_deref(), Some("ws-team-999"));
        assert_eq!(built.plan_type.as_deref(), Some("team"));
        let parsed: Value = serde_json::from_str(&built.sub2_json).unwrap();
        assert_eq!(parsed["type"], "sub2api-data");
        assert_eq!(parsed["version"], 1);
        assert_eq!(parsed["accounts"][0]["name"], "oauth---child1@example.com");
        assert_eq!(
            parsed["accounts"][0]["credentials"]["chatgpt_account_id"],
            "ws-team-999"
        );
        assert_eq!(
            parsed["accounts"][0]["credentials"]["refresh_token"],
            "rt_demo_1"
        );
        assert_eq!(
            parsed["accounts"][0]["extra"]["chatgpt_account_id"],
            "ws-team-999"
        );

        let merged = merge_sub2_bundles(&[built.sub2_json.clone(), built.sub2_json]).unwrap();
        let merged_val: Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(merged_val["type"], "sub2api-data");
        assert_eq!(merged_val["accounts"].as_array().unwrap().len(), 2);

        // 验证自定义 Sub2 导出模板参数重写与 refresh_token 提取
        let custom_tpl = Sub2ExportTemplate {
            name_prefix: "doraemon---".into(),
            concurrency: 25,
            priority: 5,
            rate_multiplier: 1.5,
            privacy_mode: "default".into(),
            proxy_url: "socks5://127.0.0.1:10808".into(),
            group_ids: "1, 2".into(),
        };
        let templated = apply_sub2_export_template(&merged, &custom_tpl).unwrap();
        let tv: Value = serde_json::from_str(&templated).unwrap();
        assert_eq!(tv["accounts"][0]["name"], "doraemon---child1@example.com");
        assert_eq!(tv["accounts"][0]["concurrency"], 25);
        assert_eq!(tv["accounts"][0]["priority"], 5);
        assert_eq!(tv["accounts"][0]["rate_multiplier"], 1.5);
        assert_eq!(tv["accounts"][0]["extra"]["privacy_mode"], "default");
        assert_eq!(tv["proxies"][0]["url"], "socks5://127.0.0.1:10808");
        assert_eq!(tv["accounts"][0]["group_ids"], json!([1, 2]));

        let (rt, idt, ws) = extract_stored_refresh_material(&templated).unwrap();
        assert_eq!(rt, "rt_demo_1");
        assert!(idt.is_some());
        assert_eq!(ws.as_deref(), Some("ws-team-999"));
    }

    #[test]
    fn parses_account_health_states_accurately() {
        let team_body = json!({
            "accounts": {
                "ws-1": {
                    "account": { "account_id": "ws-1", "structure": "workspace", "plan_type": "team", "is_deactivated": false },
                    "entitlement": { "has_active_subscription": true }
                },
                "default": {
                    "account": { "account_id": "p-1", "structure": "personal", "plan_type": "free", "is_deactivated": false }
                }
            }
        })
        .to_string();
        let h1 = parse_account_health_response(&team_body, Some("ws-1"));
        assert_eq!(h1.status, "healthy_team");
        assert_eq!(h1.workspace_id.as_deref(), Some("ws-1"));

        let dropped_body = json!({
            "accounts": {
                "default": {
                    "account": { "account_id": "p-1", "structure": "personal", "plan_type": "free", "is_deactivated": false }
                }
            }
        })
        .to_string();
        let h2 = parse_account_health_response(&dropped_body, Some("ws-1"));
        assert_eq!(h2.status, "dropped_free");
        assert_eq!(h2.plan_type.as_deref(), Some("free"));

        let banned_body = json!({
            "accounts": {
                "default": {
                    "account": { "account_id": "p-1", "structure": "personal", "plan_type": "free", "is_deactivated": true }
                }
            }
        })
        .to_string();
        let h3 = parse_account_health_response(&banned_body, None);
        assert_eq!(h3.status, "banned");
    }
}
