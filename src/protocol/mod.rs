pub mod actions;
pub mod login;
pub mod pickup;
pub mod workspace;

use std::sync::Arc;
use std::time::Duration;

use wreq::{Client, cookie::Jar};

use crate::models::StoredPersonalSession;
use crate::proxy::StickyLease;

pub const OFFICIAL_CHAT_BASE: &str = "https://chatgpt.com";
pub const OFFICIAL_AUTH_BASE: &str = "https://auth.openai.com";
pub const BROWSER_AUTH_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36";

/// 纯协议执行期的标准化错误分类，用于驱动自动换线重试 vs 精准中文失败提示。
#[derive(Debug, Clone, thiserror::Error)]
pub enum ProtocolError {
    #[error("{detail}")]
    InvalidCredentials {
        http_status: Option<u16>,
        detail: String,
    },

    #[error("平台要求 2FA 验证码，但该账号未配置 2FA 密钥，请先补充")]
    NeedsTotp,

    #[error("{detail}")]
    EmailVerificationRequired { detail: String },

    #[error("账号需要手机号验证，无法自动完成登录")]
    PhoneVerificationRequired,

    #[error("当前代理出口触发 Cloudflare / OpenAI 风控拦截，需更换 Sticky IP{detail}")]
    CloudflareChallenge {
        http_status: Option<u16>,
        detail: String,
    },

    #[error("平台限流（HTTP 429），需更换出口或稍后重试")]
    RateLimited,

    #[error("会话已过期，需要重新登录")]
    SessionExpired,

    #[error("权限不足（HTTP 403），请确认母号仍是该空间所有者")]
    PermissionDenied { http_status: Option<u16>, detail: String },

    #[error("空间订阅欠费或异常，无法发送邀请")]
    SubscriptionDelinquent,

    #[error("空间可用席位不足")]
    SeatCapacityExceeded,

    #[error("网络超时或代理连接中断: {detail}")]
    Network { detail: String },

    #[error("{message}")]
    Other {
        code: &'static str,
        http_status: Option<u16>,
        message: String,
    },
}

impl ProtocolError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidCredentials { .. } => "invalid_credentials",
            Self::NeedsTotp => "needs_totp",
            Self::EmailVerificationRequired { .. } => "email_verification_required",
            Self::PhoneVerificationRequired => "phone_verification_required",
            Self::CloudflareChallenge { .. } => "cloudflare_challenge",
            Self::RateLimited => "rate_limited",
            Self::SessionExpired => "session_expired",
            Self::PermissionDenied { .. } => "permission_denied",
            Self::SubscriptionDelinquent => "workspace_subscription_delinquent",
            Self::SeatCapacityExceeded => "seat_capacity_exceeded",
            Self::Network { .. } => "network_error",
            Self::Other { code, .. } => code,
        }
    }

    pub fn http_status(&self) -> Option<i64> {
        match self {
            Self::InvalidCredentials { http_status, .. }
            | Self::CloudflareChallenge { http_status, .. }
            | Self::PermissionDenied { http_status, .. }
            | Self::Other { http_status, .. } => http_status.map(i64::from),
            Self::RateLimited => Some(429),
            Self::SessionExpired => Some(401),
            _ => None,
        }
    }

    /// 是否属于应该“销毁当前 Sticky IP 并自动换一条新 Session 重试”的网络/风控类错误。
    pub fn should_rotate_proxy(&self) -> bool {
        matches!(
            self,
            Self::CloudflareChallenge { .. } | Self::RateLimited | Self::Network { .. }
        )
    }
}

/// 绑定到单条账号专属 StickyLease 的纯协议 HTTP 会话上下文。
/// 保证同一账号的所有步骤共享完全一致的 Chrome TLS/H2 指纹、CookieJar 与出口 IP。
pub struct AccountHttp {
    pub client: Client,
    pub jar: Arc<Jar>,
}

impl AccountHttp {
    pub fn new(lease: &StickyLease) -> Result<Self, ProtocolError> {
        let jar = Arc::new(Jar::default());
        let client = lease
            .build_client(Arc::clone(&jar), Duration::from_secs(35))
            .map_err(|detail| ProtocolError::Network { detail })?;
        Ok(Self { client, jar })
    }

    /// 将持久化缓存的 Personal Session Cookies 注入到当前 CookieJar。
    pub fn seed_session_cookies(&self, session: &StoredPersonalSession) {
        for cookie in &session.cookies {
            let host = if cookie.host.is_empty() {
                "chatgpt.com"
            } else {
                cookie.host.as_str()
            };
            let uri = format!("https://{host}/");
            let header = format!("{}={}; Path=/; Secure", cookie.name, cookie.value);
            self.jar.add(header, uri.as_str());
        }
        if !session.device_id.is_empty() {
            let did = format!("oai-did={}; Path=/; Secure", session.device_id);
            self.jar.add(did, "https://chatgpt.com/");
        }
    }

    /// 检查响应是否命中 Cloudflare 浏览器验证盾。
    pub fn is_cf_challenge(status: u16, headers: &http::HeaderMap, body: &str) -> bool {
        if let Some(val) = headers.get("cf-mitigated") {
            if val.to_str().unwrap_or("").eq_ignore_ascii_case("challenge") {
                return true;
            }
        }
        if (status == 403 || status == 503)
            && (body.contains("Just a moment")
                || body.contains("cf_chl_opt")
                || body.contains("/cdn-cgi/challenge-platform"))
        {
            return true;
        }
        false
    }
}
