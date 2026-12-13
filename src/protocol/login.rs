use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

use crate::crypto::generate_totp;
use crate::models::{AccountMaterial, StoredCookie, StoredPersonalSession};
use crate::protocol::{AccountHttp, BROWSER_AUTH_UA, OFFICIAL_AUTH_BASE, OFFICIAL_CHAT_BASE, ProtocolError};

const MAX_AUTH_HOPS: usize = 12;

/// 复用已缓存的 Personal Session：验证其未过期并向 `/api/auth/session` 快速核实仍有效。
pub async fn verify_cached_session(
    http: &AccountHttp,
    cached: &StoredPersonalSession,
) -> Result<StoredPersonalSession, ProtocolError> {
    http.seed_session_cookies(cached);
    read_personal_session(http, &cached.device_id, true).await
}

/// 100% 纯协议执行 OpenAI / ChatGPT 网页登录（Chrome TLS/H2 指纹），
/// 同时支持「有 2FA（自动算 TOTP）」与「无 2FA（跳过 MFA 直通 Session）」。
pub async fn login_personal(
    http: &AccountHttp,
    material: &AccountMaterial,
) -> Result<StoredPersonalSession, ProtocolError> {
    let device_id = Uuid::new_v4().to_string();
    let logging_id = Uuid::new_v4().to_string();

    // 0. 预热 chatgpt.com 拿首跳 Cookie（__cf_bm / oai-did）
    http.jar.add(
        format!("oai-did={device_id}; Path=/; Secure"),
        "https://chatgpt.com/",
    );
    let _ = raw_get(http, &format!("{OFFICIAL_CHAT_BASE}/"), None, "text/html,application/xhtml+xml").await?;

    // 1. 拉取 NextAuth providers 与 csrfToken 并发起 signin/openai
    let login_url = begin_account_login(http, &material.email, &device_id, &logging_id).await?;

    // 2. 跟随重定向到达 auth.openai.com/log-in 或 /log-in/password
    let (mut page_url, page_body) =
        follow_redirects(http, &login_url, &format!("{OFFICIAL_CHAT_BASE}/login")).await?;

    if !format!("{} {}", page_url, page_body)
        .to_ascii_lowercase()
        .contains("log-in/password")
    {
        // 若停留在邮箱提交页（auth.openai.com/log-in），先提交邮箱推进至密码页
        if let Ok(parsed) = Url::parse(&page_url) {
            if parsed.host_str() == Some("auth.openai.com")
                && (parsed.path() == "/log-in" || parsed.path() == "/login")
            {
                let id_payload = serde_json::json!({
                    "username": { "value": material.email, "kind": "email" }
                });
                if let Ok(id_resp) = auth_json_request(
                    http,
                    http::Method::POST,
                    &format!("{OFFICIAL_AUTH_BASE}/api/accounts/authorize/continue"),
                    Some(id_payload.to_string()),
                    "application/json",
                    &page_url,
                )
                .await
                {
                    if let Some(next_raw) = extract_continue_url(&id_resp) {
                        let next_abs = resolve_relative_url(OFFICIAL_AUTH_BASE, &next_raw)?;
                        let (u, _) = follow_redirects(http, &next_abs, &page_url).await?;
                        page_url = u;
                    }
                }
            }
        }
        if !page_url.to_ascii_lowercase().contains("log-in/password") {
            let (u, _) = follow_redirects(
                http,
                &format!("{OFFICIAL_AUTH_BASE}/log-in/password"),
                &page_url,
            )
            .await?;
            page_url = u;
        }
    }

    // 3. 提交密码校验
    let pw_payload = serde_json::json!({ "password": material.password });
    let pw_resp = auth_json_request(
        http,
        http::Method::POST,
        &format!("{OFFICIAL_AUTH_BASE}/api/accounts/password/verify"),
        Some(pw_payload.to_string()),
        "application/json",
        &page_url,
    )
    .await
    .map_err(|err| classify_credential_error(err))?;

    let raw_continue_url = extract_continue_url(&pw_resp).ok_or_else(|| ProtocolError::Other {
        code: "password_continue_missing",
        http_status: None,
        message: "密码校验响应缺少后续跳转地址".into(),
    })?;
    // 兼容 OpenAI 返回的相对 continue_url（如 `/mfa-challenge/...` 或 `/workspace`）
    let continue_url = resolve_relative_url(OFFICIAL_AUTH_BASE, &raw_continue_url)?;

    // 检查是否被导向手机验证
    if is_phone_verification_url(&continue_url) {
        return Err(ProtocolError::PhoneVerificationRequired);
    }

    // 4. 判断是否要求 TOTP 2FA（兼容有 2FA 与无 2FA 账号！）
    let mut challenge_id = extract_mfa_challenge(&continue_url, "");
    let mut after_pw_url = continue_url.clone();

    if challenge_id.is_empty() {
        let (landed_url, landed_body) = follow_redirects(
            http,
            &continue_url,
            &format!("{OFFICIAL_AUTH_BASE}/log-in/password"),
        )
        .await?;
        after_pw_url = landed_url.clone();
        if is_phone_verification_url(&landed_url) {
            return Err(ProtocolError::PhoneVerificationRequired);
        }
        if requires_totp(&landed_url, &landed_body) {
            challenge_id = extract_mfa_challenge(&landed_url, &landed_body);
            if challenge_id.is_empty() {
                return Err(ProtocolError::Other {
                    code: "mfa_challenge_missing",
                    http_status: None,
                    message: "平台要求 2FA，但未能解析出 MFA Challenge ID".into(),
                });
            }
        }
    }

    if !challenge_id.is_empty() {
        let secret = material
            .totp_secret
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or(ProtocolError::NeedsTotp)?;

        // 若距离当前 30 秒 TOTP 窗口切换不足 2 秒，短暂等待进入新窗口，避免网络往返跨窗失效
        let mut unix_now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let rem = 30 - (unix_now % 30);
        if rem <= 2 {
            tokio::time::sleep(std::time::Duration::from_secs(rem) + std::time::Duration::from_millis(250)).await;
            unix_now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
        }

        let code = generate_totp(secret, unix_now).map_err(|msg| ProtocolError::Other {
            code: "invalid_totp_secret",
            http_status: None,
            message: msg,
        })?;

        let mfa_payload = serde_json::json!({
            "code": code,
            "type": "totp",
            "id": challenge_id,
        });

        let mfa_resp = auth_json_request(
            http,
            http::Method::POST,
            &format!("{OFFICIAL_AUTH_BASE}/api/accounts/mfa/verify"),
            Some(mfa_payload.to_string()),
            "application/json",
            &after_pw_url,
        )
        .await
        .map_err(classify_credential_error)?;

        if let Some(next_raw) = extract_continue_url(&mfa_resp) {
            let next_url = resolve_relative_url(OFFICIAL_AUTH_BASE, &next_raw)?;
            let (landed_url, _) = follow_redirects(http, &next_url, &after_pw_url).await?;
            after_pw_url = landed_url;
        }
    }

    // 5. 若落在 /workspace 选择页，自动选中 Personal 账号完成 NextAuth 回调
    finish_personal_workspace_choice(http, &after_pw_url).await?;

    // 6. 读取 `/api/auth/session` 获取最终 Personal AccessToken 与 Cookies
    read_personal_session(http, &device_id, false).await
}

async fn begin_account_login(
    http: &AccountHttp,
    email: &str,
    device_id: &str,
    logging_id: &str,
) -> Result<String, ProtocolError> {
    let referer = format!("{OFFICIAL_CHAT_BASE}/login");
    let _ = auth_json_request(
        http,
        http::Method::GET,
        &format!("{OFFICIAL_CHAT_BASE}/api/auth/providers"),
        None,
        "application/json",
        &referer,
    )
    .await?;

    let csrf_body = auth_json_request(
        http,
        http::Method::GET,
        &format!("{OFFICIAL_CHAT_BASE}/api/auth/csrf"),
        None,
        "application/json",
        &referer,
    )
    .await?;

    let csrf_json: Value = serde_json::from_str(&csrf_body).map_err(|_| ProtocolError::Other {
        code: "csrf_invalid",
        http_status: None,
        message: "获取 CSRF Token 响应解析失败".into(),
    })?;
    let csrf_token = csrf_json
        .get("csrfToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtocolError::Other {
            code: "csrf_missing",
            http_status: None,
            message: "未获取到有效的 CSRF Token".into(),
        })?;

    let mut signin_url = Url::parse(&format!("{OFFICIAL_CHAT_BASE}/api/auth/signin/openai"))
        .expect("static signin url");
    signin_url
        .query_pairs_mut()
        .append_pair("prompt", "login")
        .append_pair("login_hint", email)
        .append_pair("screen_hint", "login_or_signup")
        .append_pair("ext-oai-did", device_id)
        .append_pair("auth_session_logging_id", logging_id)
        .append_pair("ext-passkey-client-capabilities", "1111");

    let form_body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("callbackUrl", &referer)
        .append_pair("csrfToken", csrf_token)
        .append_pair("json", "true")
        .finish();

    let signin_body = auth_json_request(
        http,
        http::Method::POST,
        signin_url.as_str(),
        Some(form_body),
        "application/x-www-form-urlencoded",
        &referer,
    )
    .await?;

    let signin_json: Value = serde_json::from_str(&signin_body).map_err(|_| ProtocolError::Other {
        code: "signin_invalid",
        http_status: None,
        message: "signin/openai 响应解析失败".into(),
    })?;
    signin_json
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| ProtocolError::Other {
            code: "signin_url_missing",
            http_status: None,
            message: "signin/openai 未返回认证跳转地址".into(),
        })
}

async fn finish_personal_workspace_choice(
    http: &AccountHttp,
    landing_url: &str,
) -> Result<(), ProtocolError> {
    let Ok(parsed) = Url::parse(landing_url) else {
        return Ok(());
    };
    if parsed.host_str() != Some("auth.openai.com") || parsed.path() != "/workspace" {
        return Ok(());
    }

    let dump = auth_json_request(
        http,
        http::Method::GET,
        &format!("{OFFICIAL_AUTH_BASE}/api/accounts/client_auth_session_dump"),
        None,
        "application/json",
        landing_url,
    )
    .await?;

    let root: Value = serde_json::from_str(&dump).map_err(|_| ProtocolError::Other {
        code: "workspace_choice_invalid",
        http_status: None,
        message: "解析登录空间选择页失败".into(),
    })?;

    let workspaces = root
        .pointer("/client_auth_session/workspaces")
        .and_then(Value::as_array);
    let personal_id = workspaces.and_then(|arr| {
        arr.iter().find_map(|item| {
            let kind = item.get("kind").and_then(Value::as_str)?;
            if kind == "personal" {
                item.get("id").and_then(Value::as_str).map(str::to_string)
            } else {
                None
            }
        })
    });

    if let Some(ws_id) = personal_id {
        let body = serde_json::json!({ "workspace_id": ws_id });
        let resp = auth_json_request(
            http,
            http::Method::POST,
            &format!("{OFFICIAL_AUTH_BASE}/api/accounts/workspace/select"),
            Some(body.to_string()),
            "application/json",
            landing_url,
        )
        .await?;
        if let Some(next_raw) = extract_continue_url(&resp) {
            let next_url = resolve_relative_url(OFFICIAL_AUTH_BASE, &next_raw)?;
            let _ = follow_redirects(http, &next_url, landing_url).await?;
        }
    }
    Ok(())
}

async fn read_personal_session(
    http: &AccountHttp,
    device_id: &str,
    renewal: bool,
) -> Result<StoredPersonalSession, ProtocolError> {
    let body = auth_json_request(
        http,
        http::Method::GET,
        &format!("{OFFICIAL_CHAT_BASE}/api/auth/session"),
        None,
        "application/json",
        &format!("{OFFICIAL_CHAT_BASE}/"),
    )
    .await
    .map_err(|err| match err {
        ProtocolError::SessionExpired if renewal => ProtocolError::SessionExpired,
        other => other,
    })?;

    let json: Value = serde_json::from_str(&body).map_err(|_| ProtocolError::Other {
        code: "session_json_invalid",
        http_status: None,
        message: "读取 /api/auth/session 响应格式异常".into(),
    })?;

    let access_token = json
        .get("accessToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(ProtocolError::SessionExpired)?
        .to_string();

    let now = Utc::now();
    let session_expires_at = json
        .get("expires")
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc));

    let jwt_exp = parse_jwt_expiry(&access_token);
    let expires_at = match (jwt_exp, session_expires_at) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => now + Duration::hours(1),
    };

    if expires_at <= now + Duration::minutes(1) {
        return Err(ProtocolError::SessionExpired);
    }

    let mut cookies = Vec::new();
    for host in ["chatgpt.com", "auth.openai.com"] {
        let uri = format!("https://{host}/");
        for cookie in http.jar.matches(uri.as_str()) {
            cookies.push(StoredCookie {
                name: cookie.name().to_string(),
                value: cookie.value().to_string(),
                host: host.to_string(),
            });
        }
    }

    Ok(StoredPersonalSession {
        access_token,
        device_id: device_id.to_string(),
        cookies,
        expires_at: expires_at.to_rfc3339(),
        session_expires_at: session_expires_at.map(|d| d.to_rfc3339()),
    })
}

async fn raw_get(
    http: &AccountHttp,
    url: &str,
    referer: Option<&str>,
    accept: &str,
) -> Result<(u16, http::HeaderMap, String), ProtocolError> {
    let mut req = http
        .client
        .get(url)
        .header("Accept", accept)
        .header("User-Agent", BROWSER_AUTH_UA);
    if let Some(r) = referer {
        req = req.header("Referer", r);
    }
    let resp = req.send().await.map_err(|e| ProtocolError::Network {
        detail: e.to_string(),
    })?;
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let body = resp.text().await.map_err(|e| ProtocolError::Network {
        detail: e.to_string(),
    })?;
    if AccountHttp::is_cf_challenge(status, &headers, &body) {
        return Err(ProtocolError::CloudflareChallenge {
            http_status: Some(status),
        });
    }
    Ok((status, headers, body))
}

async fn follow_redirects(
    http: &AccountHttp,
    start_url: &str,
    initial_referer: &str,
) -> Result<(String, String), ProtocolError> {
    let mut current = start_url.trim().to_string();
    let mut referer = initial_referer.to_string();

    for _ in 0..MAX_AUTH_HOPS {
        let (status, headers, body) = raw_get(
            http,
            &current,
            Some(&referer),
            "text/html,application/xhtml+xml,application/json",
        )
        .await?;

        if (300..400).contains(&status) {
            let loc = headers
                .get("location")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ProtocolError::Other {
                    code: "redirect_missing_location",
                    http_status: Some(status),
                    message: "认证重定向缺少 Location 头".into(),
                })?;
            let next = resolve_relative_url(&current, loc)?;
            referer = current;
            current = next;
            continue;
        }

        if status == 429 {
            return Err(ProtocolError::RateLimited);
        }
        if status == 401 {
            return Err(ProtocolError::SessionExpired);
        }
        if !(200..300).contains(&status) {
            return Err(ProtocolError::Other {
                code: "auth_redirect_rejected",
                http_status: Some(status),
                message: format!("认证页面返回异常状态 HTTP {status}"),
            });
        }
        return Ok((current, body));
    }

    Err(ProtocolError::Other {
        code: "redirect_limit_exceeded",
        http_status: None,
        message: "认证跳转次数超过上限".into(),
    })
}

async fn auth_json_request(
    http: &AccountHttp,
    method: http::Method,
    target: &str,
    body: Option<String>,
    content_type: &str,
    referer: &str,
) -> Result<String, ProtocolError> {
    let origin = if target.starts_with(OFFICIAL_CHAT_BASE) {
        OFFICIAL_CHAT_BASE
    } else {
        OFFICIAL_AUTH_BASE
    };

    let mut req = http
        .client
        .request(method, target)
        .header("Accept", "application/json")
        .header("User-Agent", BROWSER_AUTH_UA)
        .header("Origin", origin)
        .header("Referer", referer);

    if let Some(payload) = body {
        req = req.header("Content-Type", content_type).body(payload);
    }

    let resp = req.send().await.map_err(|e| ProtocolError::Network {
        detail: e.to_string(),
    })?;
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let text = resp.text().await.map_err(|e| ProtocolError::Network {
        detail: e.to_string(),
    })?;

    if AccountHttp::is_cf_challenge(status, &headers, &text) {
        return Err(ProtocolError::CloudflareChallenge {
            http_status: Some(status),
        });
    }

    if (300..400).contains(&status) {
        if let Some(loc) = headers
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let resolved = resolve_relative_url(target, loc)?;
            return Ok(serde_json::json!({ "continue_url": resolved }).to_string());
        }
    }

    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if !(200..300).contains(&status) {
        let detail = extract_auth_error_hint(&text);
        let msg = if detail.is_empty() {
            format!("认证接口被拒绝 (HTTP {status})")
        } else {
            format!("认证接口被拒绝 (HTTP {status}: {detail})")
        };
        return Err(ProtocolError::Other {
            code: "auth_api_rejected",
            http_status: Some(status),
            message: msg,
        });
    }
    Ok(text)
}

fn resolve_relative_url(base: &str, reference: &str) -> Result<String, ProtocolError> {
    if let Ok(abs) = Url::parse(reference) {
        return Ok(abs.to_string());
    }
    let base_url = Url::parse(base).map_err(|_| ProtocolError::Other {
        code: "invalid_redirect_base",
        http_status: None,
        message: "无效的重定向基地址".into(),
    })?;
    base_url
        .join(reference)
        .map(|u| u.to_string())
        .map_err(|_| ProtocolError::Other {
            code: "invalid_redirect_target",
            http_status: None,
            message: "无法解析重定向目标地址".into(),
        })
}

fn extract_continue_url(body: &str) -> Option<String> {
    let root: Value = serde_json::from_str(body).ok()?;
    find_continue_url(&root, 0)
}

fn find_continue_url(val: &Value, depth: usize) -> Option<String> {
    if depth > 4 {
        return None;
    }
    match val {
        Value::Object(map) => {
            for key in ["continue_url", "redirect_url", "url"] {
                if let Some(s) = map.get(key).and_then(Value::as_str).map(str::trim) {
                    if !s.is_empty() {
                        return Some(s.to_string());
                    }
                }
            }
            for key in ["payload", "page", "data"] {
                if let Some(child) = map.get(key) {
                    if let Some(found) = find_continue_url(child, depth + 1) {
                        return Some(found);
                    }
                }
            }
            None
        }
        Value::Array(items) => {
            for item in items {
                if let Some(found) = find_continue_url(item, depth + 1) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn classify_credential_error(err: ProtocolError) -> ProtocolError {
    match err {
        ProtocolError::SessionExpired => ProtocolError::InvalidCredentials {
            http_status: Some(401),
        },
        ProtocolError::Other {
            http_status: Some(status @ (400 | 401 | 403)),
            ref message,
            ..
        } => {
            let lower = message.to_ascii_lowercase();
            if status == 401
                || lower.contains("invalid")
                || lower.contains("wrong")
                || lower.contains("incorrect")
                || lower.contains("password")
                || lower.contains("totp")
                || lower.contains("mfa")
                || lower.contains("code")
            {
                ProtocolError::InvalidCredentials {
                    http_status: Some(status),
                }
            } else {
                err
            }
        }
        other => other,
    }
}

fn extract_auth_error_hint(body: &str) -> String {
    let Ok(val) = serde_json::from_str::<Value>(body) else {
        return String::new();
    };
    val.pointer("/error/code")
        .or_else(|| val.pointer("/error/message"))
        .or_else(|| val.get("code"))
        .or_else(|| val.get("message"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .chars()
        .take(120)
        .collect()
}

/// 严格基于认证域路径判断是否落在 MFA 挑战页，避免把已登录成功的 chatgpt.com 页面 JS 里的 `mfa` 字符误判为需要 2FA。
fn requires_totp(url: &str, body: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    if parsed.host_str() != Some("auth.openai.com") {
        return false;
    }
    let path = parsed.path().to_ascii_lowercase();
    if path.contains("mfa") || path.contains("totp") || path.contains("two-factor") || path.contains("authenticator") {
        return true;
    }
    !extract_mfa_challenge(url, body).is_empty()
}

fn is_phone_verification_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("phone-verification") || lower.contains("add-phone") || lower.contains("verify-phone")
}

fn extract_mfa_challenge(current_url: &str, body: &str) -> String {
    let re = Regex::new(
        r#"(?:(?:"challenge_id"|"challengeId"|"mfaChallengeId"|"mfa_challenge_id")\s*:\s*"([A-Za-z0-9_-]{8,})"|/mfa-challenge/([A-Za-z0-9_-]{8,}))"#,
    )
    .expect("valid challenge regex");
    let combined = format!("{current_url} {body}");
    if let Some(caps) = re.captures(&combined) {
        if let Some(m) = caps.get(1).or_else(|| caps.get(2)) {
            return m.as_str().trim().to_string();
        }
    }
    String::new()
}

pub fn parse_jwt_expiry(token: &str) -> Option<DateTime<Utc>> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload_b64 = parts.next()?;
    let bytes = URL_SAFE_NO_PAD.decode(payload_b64).ok()?;
    let json: Value = serde_json::from_slice(&bytes).ok()?;
    let exp = json.get("exp")?.as_i64()?;
    DateTime::from_timestamp(exp, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_totp_ignores_chatgpt_home_js_and_detects_auth_mfa() {
        // 无 2FA 登录成功后落到 chatgpt.com，正文脚本含 mfa/authenticator 不应误判为需要 2FA
        assert!(!requires_totp(
            "https://chatgpt.com/?oai-dm=1",
            "<script>const enableMfa=true; const authenticator='ok';</script>"
        ));
        // 真正的 auth.openai.com MFA 挑战页应准确命中
        assert!(requires_totp(
            "https://auth.openai.com/mfa-challenge/chal_1234567890",
            "<html></html>"
        ));
        assert_eq!(
            extract_mfa_challenge("https://auth.openai.com/mfa-challenge/chal_1234567890", ""),
            "chal_1234567890"
        );
    }

    #[test]
    fn classify_credential_error_maps_400_wrong_password() {
        let err = ProtocolError::Other {
            code: "auth_api_rejected",
            http_status: Some(400),
            message: "认证接口被拒绝 (HTTP 400: invalid_user_password)".into(),
        };
        assert!(matches!(
            classify_credential_error(err),
            ProtocolError::InvalidCredentials {
                http_status: Some(400)
            }
        ));
    }
}
