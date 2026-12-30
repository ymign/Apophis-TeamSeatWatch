use std::time::Duration;

use serde_json::Value;
use uuid::Uuid;

use crate::models::StoredPersonalSession;
use crate::protocol::{
    AccountHttp, BROWSER_ACCEPT_LANG, BROWSER_AUTH_UA, BROWSER_OAI_LANG, OFFICIAL_CHAT_BASE,
    ProtocolError,
    workspace::{WorkspaceAccess, read_workspace_invites, read_workspace_members},
};

/// 步骤 3：母号发送普通席位邀请（`skip_precheck = true` 时复用刚拉取的空间快照避免冗余双读，发送后再回读核对确认）。
/// 返回 `(http_status, Option<existing_member_id>)`：若子号已在空间中直接返回其 `member_id`。
pub async fn send_workspace_invitation(
    http: &AccountHttp,
    access: &WorkspaceAccess,
    child_email: &str,
    skip_precheck: bool,
) -> Result<(u16, Option<String>), ProtocolError> {
    let email = child_email.trim().to_ascii_lowercase();

    if !skip_precheck {
        let members = read_workspace_members(http, access).await?;
        if let Some(m) = members
            .iter()
            .find(|m| m.status == "listed" && m.email.eq_ignore_ascii_case(&email))
        {
            return Ok((200, Some(m.member_id.clone())));
        }
        let invites = read_workspace_invites(http, access).await?;
        if invites.iter().any(|i| i.email.eq_ignore_ascii_case(&email)) {
            return Ok((200, None));
        }
    }

    let path = format!("/backend-api/accounts/{}/invites", access.workspace_id);
    let url = format!("{OFFICIAL_CHAT_BASE}{path}");
    let payload = serde_json::json!({
        "email_addresses": [email],
        "role": "standard-user",
        "seat_type": "default",
        "flow_id": Uuid::new_v4().to_string(),
        "submission_id": Uuid::new_v4().to_string(),
        "resend_emails": false
    });
    let payload_str = payload.to_string();
    let auth = format!("Bearer {}", access.access_token);
    let referer = format!("{OFFICIAL_CHAT_BASE}/admin/members?tab=members");
    let headers = [
        ("Authorization", auth.as_str()),
        ("chatgpt-account-id", access.workspace_id.as_str()),
        ("Content-Type", "application/json"),
        ("Accept", "application/json"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("User-Agent", BROWSER_AUTH_UA),
        ("Origin", OFFICIAL_CHAT_BASE),
        ("Referer", referer.as_str()),
        ("Oai-Device-Id", access.device_id.as_str()),
        ("Oai-Session-Id", access.session_id.as_str()),
        ("Oai-Language", BROWSER_OAI_LANG),
        ("Sec-Fetch-Site", "same-origin"),
        ("Sec-Fetch-Mode", "cors"),
        ("Sec-Fetch-Dest", "empty"),
        ("X-OpenAI-Target-Path", path.as_str()),
        (
            "X-OpenAI-Target-Route",
            "/backend-api/accounts/{account_id}/invites",
        ),
    ];

    let (status, _headers, body) = http
        .send_resilient(http::Method::POST, &url, &headers, Some(&payload_str), 2)
        .await?;

    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if !(200..300).contains(&status) {
        let up_code = upstream_error_code(&body);
        if up_code == "workspace_subscription_delinquent" {
            return Err(ProtocolError::SubscriptionDelinquent);
        }
        if up_code.contains("seat") || up_code.contains("limit") || up_code.contains("capacity") {
            return Err(ProtocolError::SeatCapacityExceeded);
        }
        if status == 403 {
            return Err(ProtocolError::PermissionDenied {
                http_status: Some(status),
                detail: "平台拒绝发送邀请，请核对母号权限".into(),
            });
        }
        return Err(ProtocolError::Other {
            code: "invitation_rejected",
            http_status: Some(status),
            message: format!("发送邀请被平台拒绝 (HTTP {status} {up_code})"),
        });
    }

    // 回读核对确认邀请确实出现在待接受列表或成员列表（短暂重试应对读写延迟）
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
        if let Ok(inv) = read_workspace_invites(http, access).await {
            if inv.iter().any(|i| i.email.eq_ignore_ascii_case(&email)) {
                return Ok((status, None));
            }
        }
        if let Ok(mems) = read_workspace_members(http, access).await {
            if let Some(m) = mems
                .iter()
                .find(|m| m.status == "listed" && m.email.eq_ignore_ascii_case(&email))
            {
                return Ok((status, Some(m.member_id.clone())));
            }
        }
    }

    Err(ProtocolError::Other {
        code: "invitation_unconfirmed",
        http_status: Some(status),
        message: "邀请请求已返回成功，但回读邀请列表未确认到该子号".into(),
    })
}

/// 步骤 4：子号使用自身专属 Sticky 代理与 Personal Session，顺序调用
/// `/invites/request` 与 `/invites/accept` 接受目标 Team 空间邀请。
pub async fn accept_workspace_invitation(
    http: &AccountHttp,
    session: &StoredPersonalSession,
    workspace_id: &str,
) -> Result<(u16, u16), ProtocolError> {
    http.seed_session_cookies(session);

    // 4.1 发起加入申请 POST /backend-api/accounts/{workspace}/invites/request
    let req_status = child_invite_stage(http, session, workspace_id, "/invites/request", false).await?;

    // 自然操作间隔，避免毫秒级双连发触发风控
    tokio::time::sleep(Duration::from_millis(550)).await;

    // 4.2 注入 _accept_account_id Cookie 并发起接受 POST /backend-api/accounts/{workspace}/invites/accept
    let acc_status = child_invite_stage(http, session, workspace_id, "/invites/accept", true).await?;

    Ok((req_status, acc_status))
}

async fn child_invite_stage(
    http: &AccountHttp,
    session: &StoredPersonalSession,
    workspace_id: &str,
    suffix: &str,
    set_accept_cookie: bool,
) -> Result<u16, ProtocolError> {
    if set_accept_cookie {
        http.jar.add(
            format!("_accept_account_id={workspace_id}; Path=/; Secure"),
            "https://chatgpt.com/",
        );
    }

    let path = format!("/backend-api/accounts/{workspace_id}{suffix}");
    let url = format!("{OFFICIAL_CHAT_BASE}{path}");
    let auth = format!("Bearer {}", session.access_token.trim());
    let referer = format!("{OFFICIAL_CHAT_BASE}/");
    let route = format!("/backend-api/accounts/{{account_id}}{suffix}");
    let headers = [
        ("Accept", "*/*"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("Authorization", auth.as_str()),
        ("Content-Type", "application/json"),
        ("oai-device-id", session.device_id.trim()),
        ("oai-language", BROWSER_OAI_LANG),
        ("Origin", OFFICIAL_CHAT_BASE),
        ("Referer", referer.as_str()),
        ("X-Openai-Target-Path", path.as_str()),
        ("X-Openai-Target-Route", route.as_str()),
        ("Sec-Fetch-Site", "same-origin"),
        ("Sec-Fetch-Mode", "cors"),
        ("Sec-Fetch-Dest", "empty"),
        ("User-Agent", BROWSER_AUTH_UA),
    ];

    let (status, _headers, body) = http
        .send_resilient(http::Method::POST, &url, &headers, Some("{}"), 2)
        .await?;

    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if !(200..300).contains(&status) {
        let up_code = upstream_error_code(&body);
        if up_code == "workspace_join_request_pending" {
            return Err(ProtocolError::Other {
                code: "workspace_join_request_pending",
                http_status: Some(status),
                message: format!(
                    "空间实际可用席位为 0（存在平台暂缓席位 held），子号入群被转入等待所有者审批 (HTTP {status} {up_code})"
                ),
            });
        }
        return Err(ProtocolError::Other {
            code: "invitation_accept_rejected",
            http_status: Some(status),
            message: format!("子号执行 {suffix} 被平台拒绝 (HTTP {status} {up_code})"),
        });
    }

    Ok(status)
}

/// 步骤 5：母号复用自身 Sticky 代理链路，为已入群子号授予 `account-owner` 所有者权限并回读确认。
pub async fn grant_workspace_owner(
    http: &AccountHttp,
    access: &WorkspaceAccess,
    member_id: &str,
    child_email: &str,
) -> Result<u16, ProtocolError> {
    set_workspace_member_role(http, access, member_id, child_email, "owner").await
}

/// 母号通过官方 `PATCH /backend-api/accounts/{ws}/users/{member_id}` 修改空间成员角色，并回读成员表确认生效：
/// - `"owner"`  -> `account-owner`（所有者 / 最高管理权）
/// - `"admin"`  -> `account-admin`（管理员）
/// - `"member"` -> `standard-user`（普通成员）
pub async fn set_workspace_member_role(
    http: &AccountHttp,
    access: &WorkspaceAccess,
    member_id: &str,
    member_email: &str,
    target_role: &str,
) -> Result<u16, ProtocolError> {
    let (normalized_role, api_role, role_zh) = match target_role.trim().to_ascii_lowercase().as_str() {
        "owner" | "account-owner" => ("owner", "account-owner", "所有者 (Owner)"),
        "admin" | "account-admin" => ("admin", "account-admin", "管理员 (Admin)"),
        "member" | "standard-user" => ("member", "standard-user", "普通成员 (Member)"),
        _ => {
            return Err(ProtocolError::Other {
                code: "invalid_target_role",
                http_status: None,
                message: "不支持的目标角色，仅支持 owner / admin / member".into(),
            });
        }
    };

    // 已知 member_id 时直接 PATCH 省去写前多一次全量成员读；仅当 member_id 缺失时才实时回查
    let resolved_id = if !member_id.trim().is_empty() {
        member_id.trim().to_string()
    } else {
        let before = read_workspace_members(http, access).await?;
        match before.iter().find(|m| {
            m.status == "listed"
                && !member_email.trim().is_empty()
                && m.email.eq_ignore_ascii_case(member_email.trim())
        }) {
            Some(m) if m.role == normalized_role => return Ok(200),
            Some(m) => m.member_id.clone(),
            None => {
                return Err(ProtocolError::Other {
                    code: "member_not_found",
                    http_status: Some(404),
                    message: format!("空间成员表中未找到 {}，请先同步最新空间信息", member_email),
                });
            }
        }
    };

    let encoded_ws: String =
        url::form_urlencoded::byte_serialize(access.workspace_id.as_bytes()).collect();
    let encoded_member: String =
        url::form_urlencoded::byte_serialize(resolved_id.as_bytes()).collect();
    let url = format!("{OFFICIAL_CHAT_BASE}/backend-api/accounts/{encoded_ws}/users/{encoded_member}");
    let payload_str = serde_json::json!({ "role": api_role }).to_string();
    let auth = format!("Bearer {}", access.access_token);
    let referer = format!("{OFFICIAL_CHAT_BASE}/admin/members");
    let headers = [
        ("Authorization", auth.as_str()),
        ("ChatGPT-Account-ID", access.workspace_id.as_str()),
        ("Content-Type", "application/json"),
        ("Accept", "application/json"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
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

    let (status, _headers, body) = http
        .send_resilient(http::Method::PATCH, &url, &headers, Some(&payload_str), 2)
        .await?;

    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if status == 403 {
        return Err(ProtocolError::PermissionDenied {
            http_status: Some(status),
            detail: format!("平台拒绝修改为{role_zh}，请确认母号仍是该空间 Owner"),
        });
    }
    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if !(200..300).contains(&status) {
        let up_code = upstream_error_code(&body);
        return Err(ProtocolError::Other {
            code: "member_role_update_rejected",
            http_status: Some(status),
            message: format!("修改角色为{role_zh}被拒 (HTTP {status} {up_code})"),
        });
    }

    // 写后回读成员列表确认角色确实已变更（短间隔轮询最多 4 次）
    for attempt in 0..4 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        if let Ok(after) = read_workspace_members(http, access).await {
            if after.iter().any(|m| {
                m.status == "listed"
                    && (m.member_id == resolved_id
                        || (!member_email.trim().is_empty()
                            && m.email.eq_ignore_ascii_case(member_email.trim())))
                    && m.role == normalized_role
            }) {
                return Ok(status);
            }
        }
    }

    Err(ProtocolError::Other {
        code: "member_role_update_unconfirmed",
        http_status: Some(status),
        message: format!("已发送修改为{role_zh}请求，但回读成员表尚未确认生效，可稍后刷新核对"),
    })
}

/// 母号复用自身 Sticky 代理链路，从 Team 空间移除指定成员并回读成员表确认已释放席位。
/// 若传入的 `member_id` 为空（例如来自旧缓存快照），会自动先通过邮箱在实时成员表中解析精准 Member ID。
pub async fn remove_workspace_member(
    http: &AccountHttp,
    access: &WorkspaceAccess,
    member_id: &str,
    member_email: &str,
) -> Result<u16, ProtocolError> {
    // 已知 member_id 时直发 DELETE（404 视为幂等已移除），大幅减少一次前置成员表往返；仅缺 ID 时回查成员表
    let resolved_id = if !member_id.trim().is_empty() {
        member_id.trim().to_string()
    } else {
        let before = read_workspace_members(http, access).await?;
        if let Some(found) = before
            .iter()
            .find(|m| m.status == "listed" && m.email.eq_ignore_ascii_case(member_email.trim()))
        {
            found.member_id.clone()
        } else {
            return Ok(200);
        }
    };

    let encoded_ws: String =
        url::form_urlencoded::byte_serialize(access.workspace_id.as_bytes()).collect();
    let encoded_member: String =
        url::form_urlencoded::byte_serialize(resolved_id.as_bytes()).collect();
    let url = format!("{OFFICIAL_CHAT_BASE}/backend-api/accounts/{encoded_ws}/users/{encoded_member}");
    let auth = format!("Bearer {}", access.access_token);
    let referer = format!("{OFFICIAL_CHAT_BASE}/admin/members");
    let headers = [
        ("Accept", "application/json"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("Authorization", auth.as_str()),
        ("Chatgpt-Account-Id", access.workspace_id.as_str()),
        ("Content-Type", "application/json"),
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

    let (status, _headers, body) = http
        .send_resilient(http::Method::DELETE, &url, &headers, None, 2)
        .await?;

    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if status == 403 {
        return Err(ProtocolError::PermissionDenied {
            http_status: Some(status),
            detail: "无权移除该成员，请确认母号仍是空间 Owner 且目标非唯一所有者".into(),
        });
    }
    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if !(200..300).contains(&status) && status != 404 {
        let up_code = upstream_error_code(&body);
        return Err(ProtocolError::Other {
            code: "member_remove_rejected",
            http_status: Some(status),
            message: format!("移除成员被平台拒绝 (HTTP {status} {up_code})"),
        });
    }

    // 写后回读成员表确认目标已离开
    for attempt in 0..4 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        if let Ok(after) = read_workspace_members(http, access).await {
            let still_present = after.iter().any(|m| {
                m.status == "listed"
                    && (m.member_id == resolved_id
                        || (!member_email.trim().is_empty()
                            && m.email.eq_ignore_ascii_case(member_email.trim())))
            });
            if !still_present {
                return Ok(status);
            }
        }
    }

    Err(ProtocolError::Other {
        code: "member_remove_unconfirmed",
        http_status: Some(status),
        message: "已发送移除成员请求，但回读成员表仍显示在籍，请稍后刷新空间核对".into(),
    })
}

/// 母号复用自身 Sticky 代理链路，撤回空间中「暂缓席位 / 待接受邀请」的邀请并回读确认。
pub async fn revoke_workspace_invite(
    http: &AccountHttp,
    access: &WorkspaceAccess,
    invite_email: &str,
) -> Result<u16, ProtocolError> {
    let target = invite_email.trim().to_ascii_lowercase();
    if target.is_empty() {
        return Err(ProtocolError::Other {
            code: "invalid_invite_email",
            http_status: None,
            message: "待撤回邀请邮箱不能为空".into(),
        });
    }

    let path = format!("/backend-api/accounts/{}/invites", access.workspace_id);
    let url = format!("{OFFICIAL_CHAT_BASE}{path}");
    let payload_str = serde_json::json!({ "email_address": target }).to_string();
    let auth = format!("Bearer {}", access.access_token);
    let referer = format!("{OFFICIAL_CHAT_BASE}/admin/members");
    let headers = [
        ("Accept", "*/*"),
        ("Accept-Language", BROWSER_ACCEPT_LANG),
        ("Authorization", auth.as_str()),
        ("chatgpt-account-id", access.workspace_id.as_str()),
        ("Content-Type", "application/json"),
        ("Origin", OFFICIAL_CHAT_BASE),
        ("Referer", referer.as_str()),
        ("User-Agent", BROWSER_AUTH_UA),
        ("Oai-Device-Id", access.device_id.as_str()),
        ("Oai-Session-Id", access.session_id.as_str()),
        ("Oai-Language", BROWSER_OAI_LANG),
        ("Sec-Fetch-Site", "same-origin"),
        ("Sec-Fetch-Mode", "cors"),
        ("Sec-Fetch-Dest", "empty"),
        ("X-OpenAI-Target-Path", path.as_str()),
        (
            "X-OpenAI-Target-Route",
            "/backend-api/accounts/{account_id}/invites",
        ),
    ];

    let (status, _headers, body) = http
        .send_resilient(http::Method::DELETE, &url, &headers, Some(&payload_str), 2)
        .await?;

    if status == 401 {
        return Err(ProtocolError::SessionExpired);
    }
    if status == 403 {
        return Err(ProtocolError::PermissionDenied {
            http_status: Some(status),
            detail: "无权撤回该空间邀请".into(),
        });
    }
    if status == 429 {
        return Err(ProtocolError::RateLimited);
    }
    if !(200..300).contains(&status) && status != 404 {
        let up_code = upstream_error_code(&body);
        return Err(ProtocolError::Other {
            code: "invite_revoke_rejected",
            http_status: Some(status),
            message: format!("撤回暂缓邀请被平台拒绝 (HTTP {status} {up_code})"),
        });
    }

    for attempt in 0..4 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        if let Ok(after) = read_workspace_invites(http, access).await {
            if !after.iter().any(|i| i.email.eq_ignore_ascii_case(&target)) {
                return Ok(status);
            }
        }
    }

    Err(ProtocolError::Other {
        code: "invite_revoke_unconfirmed",
        http_status: Some(status),
        message: "已发送撤回邀请请求，但回读待接受列表尚未移除，请稍后刷新空间核对".into(),
    })
}

fn upstream_error_code(body: &str) -> String {
    let Ok(json) = serde_json::from_str::<Value>(body) else {
        return String::new();
    };
    json.pointer("/error/code")
        .or_else(|| json.get("detail").and_then(|d| d.get("code")))
        .or_else(|| json.get("code"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}
