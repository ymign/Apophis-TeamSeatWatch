use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

use crate::crypto::generate_totp;
use crate::models::{AccountMaterial, StoredCookie, StoredPersonalSession};
use crate::protocol::{
    AccountHttp, BROWSER_ACCEPT_LANG, BROWSER_AUTH_UA, OFFICIAL_AUTH_BASE, OFFICIAL_CHAT_BASE,
    ProtocolError, pickup::PickupSession, sanitize_network_error,
};

const MAX_AUTH_HOPS: usize = 12;

/// 登录策略偏好：
/// - `PasswordFirstWithEmailFallback`：母号默认先走密码 + 2FA，若平台触发邮箱二次验证且已配取件 URL 则自动接码通过；
/// - `EmailOtpFirst`：子号带取件 URL 时优先直接走邮箱验证码登录（避开密码二验风控），若平台要求 2FA 再自动补交 TOTP。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginPreference {
    PasswordFirstWithEmailFallback,
    EmailOtpFirst,
}

/// 纯协议登录结果（携带实际使用的登录路径标签，便于执行日志清晰展示）。
#[derive(Debug, Clone)]
pub struct LoginOutcome {
    pub session: StoredPersonalSession,
    pub method_label: String,
}

/// 复用已缓存的 Personal Session：验证其未过期并向 `/api/auth/session` 快速核实仍有效。
pub async fn verify_cached_session(
    http: &AccountHttp,
    cached: &StoredPersonalSession,
) -> Result<StoredPersonalSession, ProtocolError> {
    http.seed_session_cookies(cached);
    read_personal_session(http, &cached.device_id, true).await
}

/// 100% 纯协议执行 OpenAI / ChatGPT 网页登录（Chrome TLS/H2 指纹）：
/// - 支持「子号优先邮箱验证码登录（取件 URL 自动收码 + 可选 2FA）」；
/// - 支持「母号密码 + 2FA 登录（遇邮箱二验自动取件 URL 接码）」。
pub async fn login_personal(
    http: &AccountHttp,
    material: &AccountMaterial,
    preference: LoginPreference,
) -> Result<LoginOutcome, ProtocolError> {
    let device_id = Uuid::new_v4().to_string();
    let logging_id = Uuid::new_v4().to_string();

    // 若账号配置了取件 URL，提前建立取件会话并拍摄基线快照（记录发码前的旧信指纹）
    let mut pickup = match material.pickup_url.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(url) => {
            let sys_proxy = crate::proxy::probe_system_proxy_candidate().await;
            let mut session = PickupSession::new_with_proxy(&material.email, url, sys_proxy)?;
            session.snapshot_baseline().await;
            Some(session)
        }
        None => None,
    };

    // 0. 预热 chatgpt.com 拿首跳 Cookie（__cf_bm / oai-did）
    http.jar.add(
        format!("oai-did={device_id}; Path=/; Secure"),
        "https://chatgpt.com/",
    );
    let _ = raw_get(
        http,
        &format!("{OFFICIAL_CHAT_BASE}/"),
        None,
        "text/html,application/xhtml+xml",
    )
    .await?;

    // 1. 拉取 NextAuth providers 与 csrfToken 并发起 signin/openai
    let login_url = begin_account_login(http, &material.email, &device_id, &logging_id).await?;

    // 2. 跟随重定向到达 auth.openai.com/log-in、/log-in/password 或 /email-verification
    let (mut page_url, _) =
        follow_redirects(http, &login_url, &format!("{OFFICIAL_CHAT_BASE}/login")).await?;

    // 若停留在邮箱提交页（auth.openai.com/log-in），先提交邮箱推进至下一步（密码页或免密邮箱 OTP 页）
    if let Ok(parsed) = Url::parse(&page_url) {
        if parsed.host_str() == Some("auth.openai.com")
            && (parsed.path() == "/log-in" || parsed.path() == "/login")
        {
            let id_payload = serde_json::json!({
                "username": { "value": material.email, "kind": "email" },
                "screen_hint": "login",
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

    let mut page_body;
    let mut used_email_otp = false;
    let mut used_password = false;
    let mut used_totp = false;

    // 3. 主认证分支选择：
    //    - 若已直接落到 /email-verification（免密账号），直接走邮箱 OTP；
    //    - 若落到 /log-in/password 且策略为 EmailOtpFirst 且具备取件 URL，优先触发官方一次性邮箱验证码登录；
    //    - 否则走密码校验（母号或无取件 URL 子号）。
    if is_email_verification_url(&page_url) {
        let ps = pickup.as_mut().ok_or_else(|| {
            ProtocolError::EmailVerificationRequired {
                detail: "该账号为邮箱验证码登录模式，但未配置取件 URL，请补充 4 段格式（含取件 URL）"
                    .into(),
            }
        })?;
        let next = complete_email_otp_verification(
            http,
            ps,
            &page_url,
            page_url.to_ascii_lowercase().contains("/email-verification"),
        )
        .await?;
        used_email_otp = true;
        let (u, b) = follow_redirects(
            http,
            &next,
            &format!("{OFFICIAL_AUTH_BASE}/email-verification"),
        )
        .await?;
        page_url = u;
        page_body = b;
    } else if preference == LoginPreference::EmailOtpFirst && pickup.is_some() {
        if !page_url.to_ascii_lowercase().contains("log-in/password") {
            let (u, _) = follow_redirects(
                http,
                &format!("{OFFICIAL_AUTH_BASE}/log-in/password"),
                &page_url,
            )
            .await?;
            page_url = u;
        }

        // 在 /log-in/password 页尝试直接点击「使用一次性验证码登录」（免输密码）
        let ps = pickup.as_mut().expect("checked is_some");
        ps.mark_otp_requested();
        match trigger_one_time_email_otp_from_password_page(http, &page_url).await {
            Ok(()) => {
                let next = complete_email_otp_verification(
                    http,
                    ps,
                    &format!("{OFFICIAL_AUTH_BASE}/email-verification"),
                    true,
                )
                .await?;
                used_email_otp = true;
                let (u, b) = follow_redirects(
                    http,
                    &next,
                    &format!("{OFFICIAL_AUTH_BASE}/email-verification"),
                )
                .await?;
                page_url = u;
                page_body = b;
            }
            Err(err) if err.should_rotate_proxy() => return Err(err),
            Err(err) => {
                // 若平台策略不允许跳过密码直发 OTP（如 400/409 invalid_state），在有密码时平滑回退密码登录，
                // 若密码通过后触发二验邮箱，仍由下方统一挑战循环自动调用同一取件 URL 接码完成。
                if material.password.is_empty() {
                    return Err(err);
                }
                tracing::debug!(
                    email = %material.email,
                    error = %err,
                    "direct email-otp from password page rejected; falling back to password verify with pickup fallback"
                );
                let (u, b) = submit_password_and_follow(http, material, &page_url).await?;
                used_password = true;
                page_url = u;
                page_body = b;
            }
        }
    } else {
        if !page_url.to_ascii_lowercase().contains("log-in/password") {
            let (u, _) = follow_redirects(
                http,
                &format!("{OFFICIAL_AUTH_BASE}/log-in/password"),
                &page_url,
            )
            .await?;
            page_url = u;
        }
        let (u, b) = submit_password_and_follow(http, material, &page_url).await?;
        used_password = true;
        page_url = u;
        page_body = b;
    }

    // 4. 统一后续挑战循环（兼容任意顺序的 2FA TOTP 挑战与邮箱二次验证 /email-verification，最多 4 轮）
    for _ in 0..4 {
        if is_phone_verification_url(&page_url) {
            return Err(ProtocolError::PhoneVerificationRequired);
        }

        // 4a. TOTP 2FA 挑战
        let challenge_id = if requires_totp(&page_url, &page_body) {
            extract_mfa_challenge(&page_url, &page_body)
        } else {
            String::new()
        };
        if !challenge_id.is_empty() {
            let next_url = complete_totp_mfa_challenge(http, material, &challenge_id, &page_url).await?;
            used_totp = true;
            let (u, b) = follow_redirects(
                http,
                &next_url,
                &format!("{OFFICIAL_AUTH_BASE}/mfa-challenge/{challenge_id}"),
            )
            .await?;
            page_url = u;
            page_body = b;
            continue;
        } else if requires_totp(&page_url, &page_body) {
            return Err(ProtocolError::Other {
                code: "mfa_challenge_missing",
                http_status: None,
                message: "平台要求 2FA，但未能解析出 MFA Challenge ID".into(),
            });
        }

        // 4b. 邮箱二次验证挑战（例如母号密码登录后触发二验邮箱，自动用取件 URL 接码）
        if is_email_verification_url(&page_url) {
            let ps = pickup.as_mut().ok_or_else(|| {
                ProtocolError::EmailVerificationRequired {
                    detail: "平台触发邮箱二次验证，该账号未配置取件 URL，请补充 4 段格式（含取件 URL）后重试"
                        .into(),
                }
            })?;
            let already_sent = page_url.to_ascii_lowercase().contains("/email-verification");
            let next_url =
                complete_email_otp_verification(http, ps, &page_url, already_sent).await?;
            used_email_otp = true;
            let (u, b) = follow_redirects(
                http,
                &next_url,
                &format!("{OFFICIAL_AUTH_BASE}/email-verification"),
            )
            .await?;
            page_url = u;
            page_body = b;
            continue;
        }

        break;
    }

    // 5. 若落在 /workspace 选择页，自动选中 Personal 账号完成 NextAuth 回调
    finish_personal_workspace_choice(http, &page_url).await?;

    // 6. 读取 `/api/auth/session` 获取最终 Personal AccessToken 与 Cookies
    let session = read_personal_session(http, &device_id, false).await?;

    let mut method_parts: Vec<&'static str> = Vec::new();
    if used_password {
        method_parts.push("密码");
    }
    if used_email_otp {
        method_parts.push(if used_password { "邮箱二验" } else { "邮箱验证码" });
    }
    if used_totp {
        method_parts.push("2FA");
    }
    let method_label = if method_parts.is_empty() {
        "纯协议登录".to_string()
    } else {
        method_parts.join(" + ")
    };

    Ok(LoginOutcome {
        session,
        method_label,
    })
}

async fn submit_password_and_follow(
    http: &AccountHttp,
    material: &AccountMaterial,
    page_url: &str,
) -> Result<(String, String), ProtocolError> {
    let pw_payload = serde_json::json!({ "password": material.password });
    let pw_resp = auth_json_request(
        http,
        http::Method::POST,
        &format!("{OFFICIAL_AUTH_BASE}/api/accounts/password/verify"),
        Some(pw_payload.to_string()),
        "application/json",
        page_url,
    )
    .await
    .map_err(|err| classify_credential_error(err, "password"))?;

    let raw_continue_url = extract_continue_url(&pw_resp).ok_or_else(|| ProtocolError::Other {
        code: "password_continue_missing",
        http_status: None,
        message: "密码校验响应缺少后续跳转地址".into(),
    })?;
    let continue_url = resolve_relative_url(OFFICIAL_AUTH_BASE, &raw_continue_url)?;
    if is_phone_verification_url(&continue_url) {
        return Err(ProtocolError::PhoneVerificationRequired);
    }
    // 若直接返回 /mfa-challenge/{id} 或 /email-verification，直接交由主循环处理，避免多跳丢失状态
    if !extract_mfa_challenge(&continue_url, "").is_empty() || is_email_verification_url(&continue_url) {
        return Ok((continue_url, String::new()));
    }
    follow_redirects(
        http,
        &continue_url,
        &format!("{OFFICIAL_AUTH_BASE}/log-in/password"),
    )
    .await
}

async fn trigger_one_time_email_otp_from_password_page(
    http: &AccountHttp,
    referer: &str,
) -> Result<(), ProtocolError> {
    // 优先调用官方 email-otp/send（GET）；若服务端返回非 200（且非限流/CF），再尝试 passwordless/send-otp（POST）
    match auth_json_request(
        http,
        http::Method::GET,
        &format!("{OFFICIAL_AUTH_BASE}/api/accounts/email-otp/send"),
        None,
        "application/json",
        referer,
    )
    .await
    {
        Ok(_) => return Ok(()),
        Err(err) if err.should_rotate_proxy() => return Err(err),
        Err(_) => {}
    }

    auth_json_request(
        http,
        http::Method::POST,
        &format!("{OFFICIAL_AUTH_BASE}/api/accounts/passwordless/send-otp"),
        Some("{}".to_string()),
        "application/json",
        referer,
    )
    .await
    .map(|_| ())
}

async fn complete_email_otp_verification(
    http: &AccountHttp,
    pickup: &mut PickupSession,
    current_url: &str,
    already_sent: bool,
) -> Result<String, ProtocolError> {
    let verify_referer = format!("{OFFICIAL_AUTH_BASE}/email-verification");

    // 1. 触发发码（若服务端在跳转时已自动发码，先快速等待 10 秒看是否已收到，未收到再重发，避免打废首封邮件的 OTP）
    let mut code_opt = None;
    if already_sent {
        if let Ok(code) = pickup.wait_for_otp(std::time::Duration::from_secs(12)).await {
            code_opt = Some(code);
        }
    }

    if code_opt.is_none() {
        pickup.mark_otp_requested();
        if current_url.to_ascii_lowercase().contains("/email-otp/send") {
            let _ = auth_json_request(
                http,
                http::Method::GET,
                &format!("{OFFICIAL_AUTH_BASE}/api/accounts/email-otp/send"),
                None,
                "application/json",
                current_url,
            )
            .await?;
        } else {
            // 已有账号优先调 resend（保持同 challenge state），失败再兜底 email-otp/send
            let resend = auth_json_request(
                http,
                http::Method::POST,
                &format!("{OFFICIAL_AUTH_BASE}/api/accounts/email-otp/resend"),
                Some("{}".to_string()),
                "application/json",
                &verify_referer,
            )
            .await;
            if let Err(err) = resend {
                if err.should_rotate_proxy() {
                    return Err(err);
                }
                let _ = auth_json_request(
                    http,
                    http::Method::GET,
                    &format!("{OFFICIAL_AUTH_BASE}/api/accounts/email-otp/send"),
                    None,
                    "application/json",
                    &verify_referer,
                )
                .await?;
            }
        }
        code_opt = Some(pickup.wait_for_otp(std::time::Duration::from_secs(75)).await?);
    }

    // 2. 提交 6 位邮箱验证码校验（若首次因旧码/状态差被 401/409 拒绝，自动重发并再校验一次）
    let first_code = code_opt.expect("code present");
    let validate_body = match validate_email_otp(http, &first_code, &verify_referer).await {
        Ok(body) => body,
        Err(ProtocolError::Other {
            http_status: Some(401 | 409),
            ..
        }) => {
            pickup.mark_otp_requested();
            let _ = auth_json_request(
                http,
                http::Method::POST,
                &format!("{OFFICIAL_AUTH_BASE}/api/accounts/email-otp/resend"),
                Some("{}".to_string()),
                "application/json",
                &verify_referer,
            )
            .await;
            let retry_code = pickup.wait_for_otp(std::time::Duration::from_secs(60)).await?;
            validate_email_otp(http, &retry_code, &verify_referer).await?
        }
        Err(err) => return Err(err),
    };

    let raw_next = extract_continue_url(&validate_body).ok_or_else(|| ProtocolError::Other {
        code: "email_otp_continue_missing",
        http_status: None,
        message: "邮箱验证码校验通过，但响应缺少后续跳转地址".into(),
    })?;
    resolve_relative_url(OFFICIAL_AUTH_BASE, &raw_next)
}

async fn validate_email_otp(
    http: &AccountHttp,
    code: &str,
    referer: &str,
) -> Result<String, ProtocolError> {
    let payload = serde_json::json!({ "code": code });
    auth_json_request(
        http,
        http::Method::POST,
        &format!("{OFFICIAL_AUTH_BASE}/api/accounts/email-otp/validate"),
        Some(payload.to_string()),
        "application/json",
        referer,
    )
    .await
}

async fn complete_totp_mfa_challenge(
    http: &AccountHttp,
    material: &AccountMaterial,
    challenge_id: &str,
    prev_referer: &str,
) -> Result<String, ProtocolError> {
    let secret = material
        .totp_secret
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or(ProtocolError::NeedsTotp)?;

    // OpenAI 官方 MFA 协议要求：continue_url 中的 ID 是因子 ID，必须先访问 /mfa-challenge/{id}
    // 并调用 /api/accounts/mfa/issue_challenge 签发本次挑战，然后再计算最新 TOTP 提交 verify。
    let mfa_page_url = format!("{OFFICIAL_AUTH_BASE}/mfa-challenge/{challenge_id}");
    let _ = raw_get(
        http,
        &mfa_page_url,
        Some(prev_referer),
        "text/html,application/xhtml+xml",
    )
    .await?;

    let issue_payload = serde_json::json!({
        "id": challenge_id,
        "type": "totp",
        "force_fresh_challenge": false,
    });
    let (_issue_body, issue_server_unix) = auth_json_request_with_date(
        http,
        http::Method::POST,
        &format!("{OFFICIAL_AUTH_BASE}/api/accounts/mfa/issue_challenge"),
        Some(issue_payload.to_string()),
        "application/json",
        &mfa_page_url,
    )
    .await?;

    // 优先用 OpenAI 响应头 Date 校准服务器 UTC 时间（彻底免疫本机 Windows 时钟偏差）
    let local_now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let clock_offset: i64 = issue_server_unix
        .map(|srv| srv as i64 - local_now as i64)
        .unwrap_or(0);
    let mut synced_now = (local_now as i64 + clock_offset).max(0) as u64;

    // 若距离当前 30 秒 TOTP 窗口切换不足 3 秒，短暂等待进入新窗口，避免网络往返跨窗失效
    let rem = 30 - (synced_now % 30);
    if rem <= 3 {
        tokio::time::sleep(
            std::time::Duration::from_secs(rem) + std::time::Duration::from_millis(300),
        )
        .await;
        let local_after = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        synced_now = (local_after as i64 + clock_offset).max(0) as u64;
    }

    let code = generate_totp(secret, synced_now).map_err(|msg| ProtocolError::Other {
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
        &mfa_page_url,
    )
    .await
    .map_err(|err| classify_credential_error(err, "totp"))?;

    if let Some(next_raw) = extract_continue_url(&mfa_resp) {
        resolve_relative_url(OFFICIAL_AUTH_BASE, &next_raw)
    } else {
        Ok(mfa_page_url)
    }
}

fn is_email_verification_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    if parsed.host_str() != Some("auth.openai.com") {
        return false;
    }
    let path = parsed.path().to_ascii_lowercase();
    path.contains("/email-verification") || path.contains("/email-otp/send")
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
        .header("Accept-Language", BROWSER_ACCEPT_LANG)
        .header("User-Agent", BROWSER_AUTH_UA);
    if let Some(r) = referer {
        req = req.header("Referer", r);
    }
    let resp = req.send().await.map_err(|e| ProtocolError::Network {
        detail: sanitize_network_error(&e.to_string()),
    })?;
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let body = resp.text().await.map_err(|e| ProtocolError::Network {
        detail: sanitize_network_error(&e.to_string()),
    })?;
    if AccountHttp::is_cf_challenge(status, &headers, &body) {
        return Err(ProtocolError::CloudflareChallenge {
            http_status: Some(status),
            detail: String::new(),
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
    let (text, _) =
        auth_json_request_with_date(http, method, target, body, content_type, referer).await?;
    Ok(text)
}

async fn auth_json_request_with_date(
    http: &AccountHttp,
    method: http::Method,
    target: &str,
    body: Option<String>,
    content_type: &str,
    referer: &str,
) -> Result<(String, Option<u64>), ProtocolError> {
    let origin = if target.starts_with(OFFICIAL_CHAT_BASE) {
        OFFICIAL_CHAT_BASE
    } else {
        OFFICIAL_AUTH_BASE
    };

    let mut req = http
        .client
        .request(method, target)
        .header("Accept", "application/json")
        .header("Accept-Language", BROWSER_ACCEPT_LANG)
        .header("User-Agent", BROWSER_AUTH_UA)
        .header("Origin", origin)
        .header("Referer", referer)
        .header("Sec-Fetch-Site", "same-origin")
        .header("Sec-Fetch-Mode", "cors")
        .header("Sec-Fetch-Dest", "empty");

    if let Some(payload) = body {
        req = req.header("Content-Type", content_type).body(payload);
    }

    let resp = req.send().await.map_err(|e| ProtocolError::Network {
        detail: sanitize_network_error(&e.to_string()),
    })?;
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let server_unix = headers
        .get("date")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| DateTime::parse_from_rfc2822(s).ok())
        .map(|dt| dt.timestamp().max(0) as u64);
    let text = resp.text().await.map_err(|e| ProtocolError::Network {
        detail: sanitize_network_error(&e.to_string()),
    })?;

    if AccountHttp::is_cf_challenge(status, &headers, &text) {
        return Err(ProtocolError::CloudflareChallenge {
            http_status: Some(status),
            detail: String::new(),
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
            return Ok((
                serde_json::json!({ "continue_url": resolved }).to_string(),
                server_unix,
            ));
        }
    }

    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if !(200..300).contains(&status) {
        let detail = extract_auth_error_hint(&text);
        if status == 401 && detail.is_empty() {
            return Err(ProtocolError::SessionExpired);
        }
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
    Ok((text, server_unix))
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

fn classify_credential_error(err: ProtocolError, stage: &str) -> ProtocolError {
    let is_totp = stage == "totp";
    let base_prompt = if is_totp {
        "2FA 验证码被平台拒绝，请核对并修正该账号 2FA 密钥"
    } else {
        "账号密码被平台拒绝，请核对并修正登录密码"
    };
    match err {
        ProtocolError::SessionExpired => ProtocolError::InvalidCredentials {
            http_status: Some(401),
            detail: format!("{base_prompt} (HTTP 401)"),
        },
        ProtocolError::Other {
            http_status: Some(status @ (400 | 401 | 403)),
            ref message,
            ..
        } => {
            let lower = message.to_ascii_lowercase();
            let detail_suffix = format!(" ({message})");
            // 明确属于账号密码或 TOTP 验证码错误的特征
            let is_bad_cred = lower.contains("invalid_user_password")
                || lower.contains("wrong_password")
                || lower.contains("incorrect_password")
                || lower.contains("invalid_credentials")
                || lower.contains("invalid_password")
                || lower.contains("invalid_totp")
                || lower.contains("invalid_mfa")
                || lower.contains("invalid_verification_code")
                || lower.contains("wrong_code")
                || lower.contains("expired_code")
                || lower.contains("incorrect_code")
                || (status != 403
                    && (lower.contains("password") || lower.contains("totp") || lower.contains("mfa")));

            if is_bad_cred {
                return ProtocolError::InvalidCredentials {
                    http_status: Some(status),
                    detail: format!("{base_prompt}{detail_suffix}"),
                };
            }

            // auth.openai.com 的 HTTP 403（如 Sentinel / IP 拦截 / 地区受限 / invalid_auth_step）属于可换线风控，不应误判为密码错误
            if status == 403
                || lower.contains("sentinel")
                || lower.contains("unsupported_country")
                || lower.contains("ip_blocked")
                || lower.contains("forbidden")
            {
                return ProtocolError::CloudflareChallenge {
                    http_status: Some(status),
                    detail: detail_suffix,
                };
            }

            if status == 401 {
                return ProtocolError::InvalidCredentials {
                    http_status: Some(401),
                    detail: format!("{base_prompt}{detail_suffix}"),
                };
            }

            err
        }
        other => other,
    }
}

fn extract_auth_error_hint(body: &str) -> String {
    let trimmed = body.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        let code = val
            .pointer("/error/code")
            .or_else(|| val.get("code"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let msg = val
            .pointer("/error/message")
            .or_else(|| val.get("message"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let combined = match (code.is_empty(), msg.is_empty()) {
            (false, false) if code != msg => format!("{code}: {msg}"),
            (false, _) => code.to_string(),
            (_, false) => msg.to_string(),
            _ => String::new(),
        };
        if !combined.is_empty() {
            return combined.chars().take(180).collect();
        }
    }
    // 非 JSON 响应（如纯文本或简化 HTML 错误）也截取前缀辅助诊断
    if !trimmed.is_empty() && !trimmed.starts_with('<') {
        return trimmed.chars().take(140).collect();
    }
    String::new()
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
            classify_credential_error(err, "password"),
            ProtocolError::InvalidCredentials {
                http_status: Some(400),
                ..
            }
        ));

        let sentinel_403 = ProtocolError::Other {
            code: "auth_api_rejected",
            http_status: Some(403),
            message: "认证接口被拒绝 (HTTP 403: invalid_sentinel_token)".into(),
        };
        let mapped_403 = classify_credential_error(sentinel_403, "password");
        assert!(mapped_403.should_rotate_proxy());
        assert!(mapped_403.to_string().contains("invalid_sentinel_token"));
    }
}
