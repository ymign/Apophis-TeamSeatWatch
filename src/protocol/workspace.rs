use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use url::Url;
use uuid::Uuid;

use crate::models::{StoredCookie, StoredPersonalSession};
use crate::protocol::{
    AccountHttp, BROWSER_ACCEPT_LANG, BROWSER_AUTH_UA, BROWSER_OAI_LANG, OFFICIAL_CHAT_BASE,
    ProtocolError, login::parse_jwt_expiry, sanitize_network_error,
};

const ACCOUNTS_CHECK_URL: &str =
    "https://chatgpt.com/backend-api/accounts/check/v4-2023-04-27?timezone_offset_min=-480";

/// 通过母号 Personal Session 发现的 Team / Business 空间。
#[derive(Debug, Clone)]
pub struct DiscoveredWorkspace {
    pub platform_id: String,
    pub name: String,
    /// owner | admin | member | unknown
    pub role: String,
}

/// 换取到的指定空间操作凭据（携带该空间专属 AccessToken 与 Cookies）。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct WorkspaceAccess {
    pub workspace_id: String,
    pub access_token: String,
    pub device_id: String,
    pub session_id: String,
    pub cookies: Vec<StoredCookie>,
    pub expires_at: DateTime<Utc>,
}

/// 空间成员或待接受邀请记录。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct WorkspaceEntry {
    /// member | pending_invite
    pub kind: String,
    pub member_id: String,
    pub email: String,
    /// owner | admin | member | unknown
    pub role: String,
    /// default | prolite | usage_based | automation
    pub seat_type: String,
    /// listed | deactivated | pending
    pub status: String,
}

/// 完整空间实时快照：用于精准判定母号权限、剩余空位以及各子号入群/所有者状态。
#[derive(Debug, Clone)]
pub struct WorkspaceSnapshot {
    pub seat_limit: i64,
    pub seat_used: i64,
    pub pending_invites_default: i64,
    pub remaining_default_seats: i64,
    pub subscription_active: bool,
    pub active_until: Option<String>,
    pub members: Vec<WorkspaceEntry>,
    pub invites: Vec<WorkspaceEntry>,
}

impl WorkspaceSnapshot {
    pub fn find_member_by_email(&self, email: &str) -> Option<&WorkspaceEntry> {
        let needle = email.trim().to_ascii_lowercase();
        self.members
            .iter()
            .find(|m| m.status == "listed" && m.email.eq_ignore_ascii_case(&needle))
    }

    pub fn has_pending_invite(&self, email: &str) -> bool {
        let needle = email.trim().to_ascii_lowercase();
        self.invites
            .iter()
            .any(|i| i.email.eq_ignore_ascii_case(&needle))
    }

    pub fn member_role_for_email(&self, email: &str) -> String {
        self.find_member_by_email(email)
            .map(|m| m.role.clone())
            .unwrap_or_else(|| "unknown".into())
    }
}

/// 将平台多样的角色字段统一归一化为 owner / admin / member / unknown。
pub fn normalize_workspace_role(role: &str) -> String {
    match role.trim().to_ascii_lowercase().as_str() {
        "owner" | "workspace_owner" | "workspace owner" | "primary_owner" | "primary owner"
        | "account-owner" => "owner".into(),
        "admin" | "administrator" | "account-admin" => "admin".into(),
        "member" | "user" | "standard" | "regular" | "standard-user" => "member".into(),
        _ => "unknown".into(),
    }
}

/// 步骤 2：调用 `/backend-api/accounts/check` 发现母号名下所有 Team / Business 空间。
pub async fn discover_workspaces(
    http: &AccountHttp,
    session: &StoredPersonalSession,
) -> Result<Vec<DiscoveredWorkspace>, ProtocolError> {
    http.seed_session_cookies(session);

    let resp = http
        .client
        .get(ACCOUNTS_CHECK_URL)
        .header("Accept", "application/json")
        .header("Accept-Language", BROWSER_ACCEPT_LANG)
        .header("Authorization", format!("Bearer {}", session.access_token))
        .header("oai-device-id", &session.device_id)
        .header("oai-language", BROWSER_OAI_LANG)
        .header("Referer", format!("{OFFICIAL_CHAT_BASE}/"))
        .header("Sec-Fetch-Site", "same-origin")
        .header("Sec-Fetch-Mode", "cors")
        .header("Sec-Fetch-Dest", "empty")
        .header("User-Agent", BROWSER_AUTH_UA)
        .send()
        .await
        .map_err(|e| ProtocolError::Network {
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
    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if status == 403 {
        return Err(ProtocolError::PermissionDenied {
            http_status: Some(status),
            detail: "无权读取母号空间列表".into(),
        });
    }
    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if status != 200 {
        return Err(ProtocolError::Other {
            code: "discovery_http_error",
            http_status: Some(status),
            message: format!("发现空间接口返回异常 HTTP {status}"),
        });
    }

    parse_accounts_check_workspaces(&body)
}

pub fn parse_accounts_check_workspaces(body: &str) -> Result<Vec<DiscoveredWorkspace>, ProtocolError> {
    let root: Value = serde_json::from_str(body).map_err(|_| ProtocolError::Other {
        code: "discovery_json_invalid",
        http_status: Some(200),
        message: "发现空间响应 JSON 解析失败".into(),
    })?;

    let accounts = root
        .get("accounts")
        .and_then(Value::as_object)
        .ok_or_else(|| ProtocolError::Other {
            code: "discovery_accounts_missing",
            http_status: Some(200),
            message: "发现空间响应缺少 accounts 字段".into(),
        })?;

    let mut keys: Vec<&String> = accounts.keys().collect();
    keys.sort();

    let mut workspaces = Vec::new();
    let mut seen = HashSet::new();

    for key in keys {
        let Some(account) = accounts.get(key).and_then(|v| v.get("account")) else {
            continue;
        };
        let id = account
            .get("account_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let name = account
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let plan = account
            .get("plan_type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let structure = account
            .get("structure")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let kind = account
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();

        let is_excluded = |v: &str| matches!(v, "personal" | "free" | "default");
        if is_excluded(&key.to_ascii_lowercase())
            || is_excluded(&id.to_ascii_lowercase())
            || is_excluded(&plan)
            || is_excluded(&structure)
            || is_excluded(&kind)
        {
            continue;
        }

        if structure != "workspace" || (plan != "team" && plan != "business") {
            continue;
        }
        if id.is_empty() || name.is_empty() || !seen.insert(id.to_string()) {
            continue;
        }

        let role = extract_role_from_account(account);
        workspaces.push(DiscoveredWorkspace {
            platform_id: id.to_string(),
            name: name.to_string(),
            role: normalize_workspace_role(&role),
        });
    }

    Ok(workspaces)
}

fn extract_role_from_account(account: &Value) -> String {
    let containers = [
        Some(account),
        account.get("membership"),
        account.get("workspace_membership"),
        account.get("user"),
    ];
    for container in containers.into_iter().flatten() {
        for field in [
            "workspace_role",
            "workspaceRole",
            "account_role",
            "accountRole",
            "role",
        ] {
            if let Some(v) = container.get(field).and_then(Value::as_str).map(str::trim) {
                if !v.is_empty() {
                    return v.to_string();
                }
            }
        }
    }
    String::new()
}

/// 为已发现的 Team 空间换取空间专属 Bearer Token（复用母号同一 Sticky 代理链路）。
pub async fn exchange_workspace_token(
    http: &AccountHttp,
    session: &StoredPersonalSession,
    workspace_id: &str,
) -> Result<WorkspaceAccess, ProtocolError> {
    http.seed_session_cookies(session);
    // 注入与官网一致的空间切换 Cookie
    for cookie_str in [
        format!("_account={workspace_id}; Path=/; Secure"),
        "_account_is_fedramp=false; Path=/; Secure".to_string(),
        format!("oai-workspace={workspace_id}; Path=/; Secure"),
    ] {
        http.jar.add(cookie_str, "https://chatgpt.com/");
    }

    let mut url = Url::parse(&format!("{OFFICIAL_CHAT_BASE}/api/auth/session")).expect("static url");
    url.query_pairs_mut()
        .append_pair("exchange_workspace_token", "true")
        .append_pair("workspace_id", workspace_id)
        .append_pair("reason", "setCurrentAccountWithoutRedirect");

    let resp = http
        .client
        .get(url.as_str())
        .header("User-Agent", BROWSER_AUTH_UA)
        .header("Accept", "*/*")
        .header("Accept-Language", BROWSER_ACCEPT_LANG)
        .header("Oai-Device-Id", &session.device_id)
        .header("Oai-Language", BROWSER_OAI_LANG)
        .header("Sec-Fetch-Site", "same-origin")
        .header("Sec-Fetch-Mode", "cors")
        .header("Sec-Fetch-Dest", "empty")
        .header("X-Openai-Target-Path", "/api/auth/session")
        .header("X-Openai-Target-Route", "/api/auth/session")
        .header("Referer", format!("{OFFICIAL_CHAT_BASE}/"))
        .send()
        .await
        .map_err(|e| ProtocolError::Network {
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
    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if status == 403 {
        return Err(ProtocolError::PermissionDenied {
            http_status: Some(status),
            detail: "母号无权切换至该空间".into(),
        });
    }
    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if status != 200 {
        return Err(ProtocolError::Other {
            code: "workspace_exchange_failed",
            http_status: Some(status),
            message: format!("空间 Token 换取失败 (HTTP {status})"),
        });
    }

    let json: Value = serde_json::from_str(&body).map_err(|_| ProtocolError::Other {
        code: "workspace_exchange_json_invalid",
        http_status: Some(200),
        message: "空间 Token 响应 JSON 解析失败".into(),
    })?;

    let access_token = json
        .get("accessToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtocolError::Other {
            code: "workspace_token_missing",
            http_status: Some(200),
            message: "换取空间 Token 响应中缺少 accessToken".into(),
        })?
        .to_string();

    let expires_at = parse_jwt_expiry(&access_token)
        .unwrap_or_else(|| Utc::now() + Duration::minutes(45));

    let mut cookies = Vec::new();
    for cookie in http.jar.matches("https://chatgpt.com/") {
        cookies.push(StoredCookie {
            name: cookie.name().to_string(),
            value: cookie.value().to_string(),
            host: "chatgpt.com".to_string(),
        });
    }

    Ok(WorkspaceAccess {
        workspace_id: workspace_id.to_string(),
        access_token,
        device_id: session.device_id.clone(),
        session_id: Uuid::new_v4().to_string(),
        cookies,
        expires_at,
    })
}

/// 读取完整空间快照（订阅席位上限 + 已占席位 + 完整成员表 + 完整待接受邀请表）。
pub async fn read_workspace_snapshot(
    http: &AccountHttp,
    access: &WorkspaceAccess,
) -> Result<WorkspaceSnapshot, ProtocolError> {
    let sub_url = format!(
        "{OFFICIAL_CHAT_BASE}/backend-api/subscriptions?account_id={}",
        url::form_urlencoded::byte_serialize(access.workspace_id.as_bytes()).collect::<String>()
    );
    let sub_body = workspace_get(http, access, &sub_url, "subscriptions").await?;
    let sub_json: Value = serde_json::from_str(&sub_body).map_err(|_| ProtocolError::Other {
        code: "subscription_invalid",
        http_status: Some(200),
        message: "订阅信息响应解析失败".into(),
    })?;

    let delinquent = sub_json
        .get("is_delinquent")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_active = sub_json
        .get("is_active")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let subscription_active = !delinquent && is_active;
    let active_until = sub_json
        .get("active_until")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut default_paid = sub_json
        .get("seats_entitled")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if let Some(arr) = sub_json.get("seat_capacity").and_then(Value::as_array) {
        for item in arr {
            if item.get("type").and_then(Value::as_str) == Some("default") {
                if let Some(p) = item.get("paid").and_then(Value::as_i64) {
                    default_paid = p;
                }
            }
        }
    }

    let counts_url = format!(
        "{OFFICIAL_CHAT_BASE}/backend-api/accounts/{}/users/seat_type_counts",
        access.workspace_id
    );
    let counts_body = workspace_get(http, access, &counts_url, "seat_type_counts").await?;
    let counts_json: Value = serde_json::from_str(&counts_body).unwrap_or(Value::Null);
    let default_occupied = counts_json
        .pointer("/seat_type_counts/default")
        .and_then(Value::as_i64)
        .or_else(|| sub_json.get("seats_in_use").and_then(Value::as_i64))
        .unwrap_or(0);

    let members = read_workspace_members(http, access).await?;
    let invites = read_workspace_invites(http, access).await?;

    let pending_invites_default = invites
        .iter()
        .filter(|i| i.seat_type == "default" || i.seat_type.is_empty())
        .count() as i64;
    let remaining_default_seats = (default_paid - default_occupied - pending_invites_default).max(0);

    Ok(WorkspaceSnapshot {
        seat_limit: default_paid,
        seat_used: default_occupied,
        pending_invites_default,
        remaining_default_seats,
        subscription_active,
        active_until,
        members,
        invites,
    })
}

/// 分页读取空间全部成员列表（用于核对入群与所有者角色）。
pub async fn read_workspace_members(
    http: &AccountHttp,
    access: &WorkspaceAccess,
) -> Result<Vec<WorkspaceEntry>, ProtocolError> {
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut offset = 0usize;

    loop {
        let url = format!(
            "{OFFICIAL_CHAT_BASE}/backend-api/accounts/{}/users?offset={offset}&limit=100&query=",
            access.workspace_id
        );
        let body = workspace_get(http, access, &url, "workspace_members").await?;
        let page: Value = serde_json::from_str(&body).map_err(|_| ProtocolError::Other {
            code: "members_json_invalid",
            http_status: Some(200),
            message: "成员列表响应解析失败".into(),
        })?;

        let items = page
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| ProtocolError::Other {
                code: "members_items_missing",
                http_status: Some(200),
                message: "成员列表响应缺少 items".into(),
            })?;
        let total = page.get("total").and_then(Value::as_u64).unwrap_or(items.len() as u64) as usize;

        for raw in items {
            let id = raw
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| raw.get("account_user_id").and_then(Value::as_str))
                .unwrap_or("")
                .trim()
                .to_string();
            let email = raw
                .get("email")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let role = normalize_workspace_role(
                raw.get("role").and_then(Value::as_str).unwrap_or(""),
            );
            let seat_type = raw
                .get("seat_type")
                .and_then(Value::as_str)
                .unwrap_or("default")
                .trim()
                .to_ascii_lowercase();
            let deactivated = raw
                .get("deactivated_time")
                .is_some_and(|v| !v.is_null());

            if !id.is_empty() && seen.insert(id.clone()) {
                entries.push(WorkspaceEntry {
                    kind: "member".into(),
                    member_id: id,
                    email,
                    role,
                    seat_type,
                    status: if deactivated { "deactivated" } else { "listed" }.into(),
                });
            }
        }

        offset += items.len();
        if items.is_empty() || offset >= total || offset >= 1000 {
            break;
        }
    }

    Ok(entries)
}

/// 分页读取空间全部待接受邀请列表。
pub async fn read_workspace_invites(
    http: &AccountHttp,
    access: &WorkspaceAccess,
) -> Result<Vec<WorkspaceEntry>, ProtocolError> {
    let mut by_email: HashMap<String, WorkspaceEntry> = HashMap::new();
    let mut offset = 0usize;

    loop {
        let url = format!(
            "{OFFICIAL_CHAT_BASE}/backend-api/accounts/{}/invites?limit=100&offset={offset}",
            access.workspace_id
        );
        let body = workspace_get(http, access, &url, "outbound_invites").await?;
        let page: Value = serde_json::from_str(&body).map_err(|_| ProtocolError::Other {
            code: "invites_json_invalid",
            http_status: Some(200),
            message: "邀请列表响应解析失败".into(),
        })?;

        let items = page
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| ProtocolError::Other {
                code: "invites_items_missing",
                http_status: Some(200),
                message: "邀请列表响应缺少 items".into(),
            })?;
        let total = page.get("total").and_then(Value::as_u64).unwrap_or(items.len() as u64) as usize;

        for raw in items {
            let email = raw
                .get("email_address")
                .and_then(Value::as_str)
                .or_else(|| raw.get("email").and_then(Value::as_str))
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let status_str = match raw.get("status") {
                Some(Value::String(s)) => s.trim().to_ascii_lowercase(),
                Some(Value::Number(n)) => n.to_string(),
                _ => "pending".into(),
            };
            if status_str != "pending" && status_str != "2" {
                continue;
            }
            let seat_type = raw
                .get("seat_type")
                .and_then(Value::as_str)
                .unwrap_or("default")
                .trim()
                .to_ascii_lowercase();
            if !email.is_empty() {
                by_email.entry(email.clone()).or_insert(WorkspaceEntry {
                    kind: "pending_invite".into(),
                    member_id: String::new(),
                    email,
                    role: "member".into(),
                    seat_type,
                    status: "pending".into(),
                });
            }
        }

        offset += items.len();
        if items.is_empty() || offset >= total || offset >= 1000 {
            break;
        }
    }

    Ok(by_email.into_values().collect())
}

async fn workspace_get(
    http: &AccountHttp,
    access: &WorkspaceAccess,
    url: &str,
    endpoint: &str,
) -> Result<String, ProtocolError> {
    let mut req = http
        .client
        .get(url)
        .header("Accept", "application/json")
        .header("Accept-Language", BROWSER_ACCEPT_LANG)
        .header("Authorization", format!("Bearer {}", access.access_token))
        .header("Origin", OFFICIAL_CHAT_BASE)
        .header("Referer", format!("{OFFICIAL_CHAT_BASE}/admin/members"))
        .header("User-Agent", BROWSER_AUTH_UA)
        .header("Oai-Device-Id", &access.device_id)
        .header("Oai-Session-Id", &access.session_id)
        .header("Oai-Language", BROWSER_OAI_LANG)
        .header("Sec-Fetch-Site", "same-origin")
        .header("Sec-Fetch-Mode", "cors")
        .header("Sec-Fetch-Dest", "empty");

    if matches!(endpoint, "workspace_members" | "outbound_invites") {
        req = req
            .header("Cache-Control", "no-cache")
            .header("Pragma", "no-cache");
    }

    if endpoint == "outbound_invites" {
        req = req
            .header("chatgpt-account-id", &access.workspace_id)
            .header(
                "X-OpenAI-Target-Path",
                format!("/backend-api/accounts/{}/invites", access.workspace_id),
            )
            .header(
                "X-OpenAI-Target-Route",
                "/backend-api/accounts/{account_id}/invites",
            );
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
    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if status == 403 {
        return Err(ProtocolError::PermissionDenied {
            http_status: Some(status),
            detail: format!("读取 {endpoint} 权限不足"),
        });
    }
    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if status != 200 {
        return Err(ProtocolError::Other {
            code: "workspace_read_failed",
            http_status: Some(status),
            message: format!("读取 {endpoint} 失败 (HTTP {status})"),
        });
    }

    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_team_workspaces_and_skips_personal() {
        let sample = r#"{
            "accounts": {
                "default": {"account": {"account_id": "pers-1", "name": "Personal", "plan_type": "free", "structure": "personal"}},
                "ws-1": {"account": {"account_id": "ws-1", "name": "Acme Team", "plan_type": "team", "structure": "workspace", "account_role": "account-owner"}},
                "ws-2": {"account": {"account_id": "ws-2", "name": "ReadOnly Team", "plan_type": "business", "structure": "workspace", "membership": {"role": "standard-user"}}}
            }
        }"#;
        let list = parse_accounts_check_workspaces(sample).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].platform_id, "ws-1");
        assert_eq!(list[0].role, "owner");
        assert_eq!(list[1].platform_id, "ws-2");
        assert_eq!(list[1].role, "member");
    }
}
