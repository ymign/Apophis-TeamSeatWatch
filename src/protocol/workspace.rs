use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;
use uuid::Uuid;

use crate::models::{StoredCookie, StoredPersonalSession};
use crate::protocol::{
    AccountHttp, BROWSER_ACCEPT_LANG, BROWSER_AUTH_UA, BROWSER_OAI_LANG, OFFICIAL_CHAT_BASE,
    ProtocolError, login::parse_jwt_expiry,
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

/// 换取到的指定空间操作凭据（携带该空间专属 AccessToken 与 Cookies，支持加密持久化至 SQLite 跨重启复用）。
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// OpenAI 平台冻结/暂缓席位（`seat_capacity[default].held`，例如曾移除/封禁成员或计划变更留下的不可分配席位）。
    pub held_seats_default: i64,
    /// 待接受邀请占用的默认席位（`/invites` 列表中的 pending 邀请数）。
    pub pending_invites_default: i64,
    pub remaining_default_seats: i64,
    pub subscription_active: bool,
    pub active_until: Option<String>,
    pub members: Vec<WorkspaceEntry>,
    pub invites: Vec<WorkspaceEntry>,
}

impl WorkspaceSnapshot {
    /// 总暂缓席位 = 平台冻结暂缓席位 (`held`) + 待接受邀请数 (`pending_invites_default`)。
    pub fn total_deferred_seats(&self) -> i64 {
        self.held_seats_default.max(0) + self.pending_invites_default.max(0)
    }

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

    let auth = format!("Bearer {}", session.access_token);
    let referer = format!("{OFFICIAL_CHAT_BASE}/");
    let headers = [
        ("Accept", "application/json"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("Authorization", auth.as_str()),
        ("oai-device-id", session.device_id.as_str()),
        ("oai-language", BROWSER_OAI_LANG),
        ("Referer", referer.as_str()),
        ("Sec-Fetch-Site", "same-origin"),
        ("Sec-Fetch-Mode", "cors"),
        ("Sec-Fetch-Dest", "empty"),
        ("User-Agent", BROWSER_AUTH_UA),
    ];

    let (status, _headers, body) = http
        .send_resilient(http::Method::GET, ACCOUNTS_CHECK_URL, &headers, None, 3)
        .await?;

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

    let referer = format!("{OFFICIAL_CHAT_BASE}/");
    let headers = [
        ("User-Agent", BROWSER_AUTH_UA),
        ("Accept", "*/*"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("Oai-Device-Id", session.device_id.as_str()),
        ("Oai-Language", BROWSER_OAI_LANG),
        ("Sec-Fetch-Site", "same-origin"),
        ("Sec-Fetch-Mode", "cors"),
        ("Sec-Fetch-Dest", "empty"),
        ("X-Openai-Target-Path", "/api/auth/session"),
        ("X-Openai-Target-Route", "/api/auth/session"),
        ("Referer", referer.as_str()),
    ];

    let (status, _headers, body) = http
        .send_resilient(http::Method::GET, url.as_str(), &headers, None, 3)
        .await?;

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

/// 并发读取完整空间快照（订阅席位上限 + 已占席位 + 完整成员表 + 完整待接受邀请表），提速 3-4 倍且每路自带传输层自愈重试。
pub async fn read_workspace_snapshot(
    http: &AccountHttp,
    access: &WorkspaceAccess,
) -> Result<WorkspaceSnapshot, ProtocolError> {
    let sub_url = format!(
        "{OFFICIAL_CHAT_BASE}/backend-api/subscriptions?account_id={}",
        url::form_urlencoded::byte_serialize(access.workspace_id.as_bytes()).collect::<String>()
    );
    let counts_url = format!(
        "{OFFICIAL_CHAT_BASE}/backend-api/accounts/{}/users/seat_type_counts",
        access.workspace_id
    );

    let (sub_body, counts_body, members, invites) = tokio::try_join!(
        workspace_get(http, access, &sub_url, "subscriptions"),
        workspace_get(http, access, &counts_url, "seat_type_counts"),
        read_workspace_members(http, access),
        read_workspace_invites(http, access),
    )?;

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
    let mut default_held = 0i64;
    let mut default_available_api: Option<i64> = None;
    if let Some(arr) = sub_json.get("seat_capacity").and_then(Value::as_array) {
        for item in arr {
            if item.get("type").and_then(Value::as_str) == Some("default") {
                if let Some(p) = item.get("paid").and_then(Value::as_i64) {
                    default_paid = p;
                }
                if let Some(h) = item.get("held").and_then(Value::as_i64) {
                    default_held = h.max(0);
                }
                if let Some(a) = item.get("available").and_then(Value::as_i64) {
                    default_available_api = Some(a.max(0));
                }
            }
        }
    }

    let counts_json: Value = serde_json::from_str(&counts_body).unwrap_or(Value::Null);
    let default_occupied = counts_json
        .pointer("/seat_type_counts/default")
        .and_then(Value::as_i64)
        .or_else(|| sub_json.get("seats_in_use").and_then(Value::as_i64))
        .unwrap_or(0);

    let pending_invites_default = invites
        .iter()
        .filter(|i| i.seat_type == "default" || i.seat_type.is_empty())
        .count() as i64;
    let (held_seats_default, remaining_default_seats) = compute_default_seat_availability(
        default_paid,
        default_occupied,
        default_held,
        default_available_api,
        pending_invites_default,
    );

    Ok(WorkspaceSnapshot {
        seat_limit: default_paid,
        seat_used: default_occupied,
        held_seats_default,
        pending_invites_default,
        remaining_default_seats,
        subscription_active,
        active_until,
        members,
        invites,
    })
}

/// 根据 OpenAI 订阅容量字段精确计算「平台暂缓席位 (`held`)」与「真实可用空位」：
/// 必须扣除 `held` 冻结席位并尊重官方 `available`，防止将平台暂缓席位误判为可邀请空位。
fn compute_default_seat_availability(
    paid: i64,
    occupied: i64,
    held: i64,
    api_available: Option<i64>,
    pending_invites: i64,
) -> (i64, i64) {
    let held_clean = held.max(0);
    let invites_clean = pending_invites.max(0);
    let computed_remaining = (paid - occupied - held_clean - invites_clean).max(0);
    let remaining = match api_available {
        Some(avail) => (avail.max(0) - invites_clean).max(0).min(computed_remaining),
        None => computed_remaining,
    };
    // 若官方明确报告 available=0 且 paid > occupied + held，则差额也属于平台暂缓锁定席位
    let inferred_held = match api_available {
        Some(avail) => (paid - occupied - avail.max(0)).max(held_clean).max(0),
        None => held_clean,
    };
    (inferred_held, remaining)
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
    let auth = format!("Bearer {}", access.access_token);
    let referer = format!("{OFFICIAL_CHAT_BASE}/admin/members");
    let target_path = format!("/backend-api/accounts/{}/invites", access.workspace_id);
    let mut headers: Vec<(&str, &str)> = vec![
        ("Accept", "application/json"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("Authorization", auth.as_str()),
        ("Origin", OFFICIAL_CHAT_BASE),
        ("Referer", referer.as_str()),
        ("User-Agent", BROWSER_AUTH_UA),
        ("Oai-Device-Id", access.device_id.as_str()),
        ("Oai-Session-Id", access.session_id.as_str()),
        ("Oai-Language", BROWSER_OAI_LANG),
        ("Sec-Fetch-Site", "same-origin"),
        ("Sec-Fetch-Mode", "cors"),
        ("Sec-Fetch-Dest", "empty"),
    ];

    if matches!(endpoint, "workspace_members" | "outbound_invites") {
        headers.push(("Cache-Control", "no-cache"));
        headers.push(("Pragma", "no-cache"));
    }

    if endpoint == "outbound_invites" {
        headers.push(("chatgpt-account-id", access.workspace_id.as_str()));
        headers.push(("X-OpenAI-Target-Path", target_path.as_str()));
        headers.push((
            "X-OpenAI-Target-Route",
            "/backend-api/accounts/{account_id}/invites",
        ));
    }

    let (status, _headers, body) = http
        .send_resilient(http::Method::GET, url, &headers, None, 3)
        .await?;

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

    #[test]
    fn computes_held_seats_as_deferred_and_zero_remaining() {
        // 真实复现场景：paid=5, assigned=4, held=1, available=0, invites=0 -> 暂缓 1，可用 0
        let (held, rem) = compute_default_seat_availability(5, 4, 1, Some(0), 0);
        assert_eq!(held, 1);
        assert_eq!(rem, 0);

        // 正常有空位 + 待接受邀请：paid=5, assigned=2, held=0, available=3, invites=1 -> 暂缓 0(+1)，可用 2
        let (held2, rem2) = compute_default_seat_availability(5, 2, 0, Some(3), 1);
        assert_eq!(held2, 0);
        assert_eq!(rem2, 2);
    }
}
