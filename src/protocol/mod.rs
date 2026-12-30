pub mod actions;
pub mod login;
pub mod oauth;
pub mod pickup;
pub mod workspace;

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use wreq::{Client, Proxy, cookie::Jar, redirect::Policy};
use wreq_util::{Emulation, Platform, Profile};

use crate::models::StoredPersonalSession;
use crate::proxy::StickyLease;

pub const OFFICIAL_CHAT_BASE: &str = "https://chatgpt.com";
pub const OFFICIAL_AUTH_BASE: &str = "https://auth.openai.com";
pub const BROWSER_AUTH_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36";
pub const BROWSER_ACCEPT_LANG: &str = "en-US,en;q=0.9";
pub const BROWSER_OAI_LANG: &str = "en-US";

/// 清洗并中文化底层网络/代理报错，同时彻底抹除 URL 中可能携带的取件 token / 代理密码，防止敏感凭据落库或暴露在日志终端。
pub fn sanitize_network_error(raw: &str) -> String {
    // 1. 屏蔽 URL 中的代理账号密码 scheme://user:pass@host -> scheme://***@host
    let mut cleaned = if let Ok(re) = regex::Regex::new(r"(?i)(https?|socks5h?)://[^/\s@]+@") {
        re.replace_all(raw, "$1://***@").into_owned()
    } else {
        raw.to_string()
    };
    // 2. 屏蔽查询参数中的 token/key/password/secret 值
    if let Ok(re) =
        regex::Regex::new(r"(?i)([?&#](?:token|key|api_?key|password|pass|secret|code)=)[^&\s)'\x22]+")
    {
        cleaned = re.replace_all(&cleaned, "${1}***").into_owned();
    }

    let lower = cleaned.to_ascii_lowercase();
    let zh_hint = if lower.contains("proxyconnect") || lower.contains("proxy connect") {
        Some("代理网关握手失败")
    } else if lower.contains("client error (connect)") {
        Some("TCP 连接建立超时或被阻断（常见于本地 DNS 污染或 IPv6 漏网）")
    } else if lower.contains("timed out") || lower.contains("timeout") {
        Some("连接或读取超时")
    } else if lower.contains("dns") || lower.contains("failed to lookup") {
        Some("域名 DNS 解析失败")
    } else if lower.contains("connection reset") || lower.contains("broken pipe") {
        Some("远端主动断开连接")
    } else if lower.contains("connection refused") {
        Some("目标端口拒绝连接")
    } else if lower.contains("tls") || lower.contains("ssl") || lower.contains("handshake") {
        Some("TLS 握手异常")
    } else {
        None
    };

    let compact: String = cleaned.chars().take(180).collect();
    match zh_hint {
        Some(hint) => format!("{hint}（{compact}）"),
        None => compact,
    }
}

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
/// 保证同一账号的所有步骤共享完全一致的 Chrome TLS/H2 指纹、CookieJar 与出口 IP；
/// 内置单请求传输层自愈重试：遇到代理隧道僵死（`SendRequest` / `Connect` / 瞬时超时）时，
/// 在不更换出口 IP、不丢 Cookie 的前提下重建干净 TCP/TLS 连接池并秒级重发。
pub struct AccountHttp {
    client: RwLock<Client>,
    pub jar: Arc<Jar>,
    proxy_url: Option<String>,
    timeout: Duration,
}

impl AccountHttp {
    pub fn new(lease: &StickyLease) -> Result<Self, ProtocolError> {
        let jar = Arc::new(Jar::default());
        let timeout = Duration::from_secs(30);
        let client = lease
            .build_client(Arc::clone(&jar), timeout)
            .map_err(|detail| ProtocolError::Network { detail })?;
        Ok(Self {
            client: RwLock::new(client),
            jar,
            proxy_url: lease.proxy_url.clone(),
            timeout,
        })
    }

    /// 获取当前底层 HTTP 客户端快照（共享同一 CookieJar）。
    pub fn client(&self) -> Client {
        self.client.read().unwrap().clone()
    }

    /// 在保持相同 Sticky 代理与相同 CookieJar 的前提下重建连接池，彻底清除僵死的 HTTP/2 代理隧道。
    pub fn reset_connection_pool(&self) {
        let mut builder = Client::builder()
            .emulation(
                Emulation::builder()
                    .profile(Profile::Chrome142)
                    .platform(Platform::Windows)
                    .build(),
            )
            .cookie_provider(Arc::clone(&self.jar))
            .redirect(Policy::none())
            .local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
            .tcp_nodelay(true)
            .tcp_keepalive(Some(Duration::from_secs(15)))
            .pool_idle_timeout(Some(Duration::from_secs(15)))
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(20))
            .timeout(self.timeout);

        match &self.proxy_url {
            Some(raw) => {
                if let Ok(proxy) = Proxy::all(raw) {
                    builder = builder.proxy(proxy);
                } else {
                    return;
                }
            }
            None => {
                builder = builder.no_proxy();
            }
        }

        if let Ok(fresh) = builder.build() {
            *self.client.write().unwrap() = fresh;
        }
    }

    /// 统一的高可靠协议请求执行器：
    /// - 任意接口遇到 TCP Connect 超时、代理隧道断流（`SendRequest`）或响应体读取中断时，
    ///   自动重置底层连接池（保留全部 Cookie 与原 Sticky 出口）并短退避重试，极大降低共享节点与住宅代理抖动导致的失败率；
    /// - 对 502/503/504 等非 Cloudflare 盾的上游网关瞬时错误同样自动重试；
    /// - `max_retries` 建议：GET/幂等读传 `3`（共 4 次），写操作传 `2`（共 3 次，且仅在网络传输失败或 502/503/504 时重试）。
    pub async fn send_resilient(
        &self,
        method: http::Method,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
        max_retries: usize,
    ) -> Result<(u16, http::HeaderMap, String), ProtocolError> {
        let mut last_err = ProtocolError::Network {
            detail: "网络请求失败".into(),
        };

        for attempt in 0..=max_retries {
            if attempt > 0 {
                let backoff_ms = match attempt {
                    1 => 450,
                    2 => 1100,
                    _ => 2000,
                };
                tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
            }

            let client = self.client();
            let mut req = client.request(method.clone(), url);
            for (k, v) in headers {
                req = req.header(*k, *v);
            }
            if let Some(payload) = body {
                req = req.body(payload.to_string());
            }

            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    let detail = sanitize_network_error(&e.to_string());
                    last_err = ProtocolError::Network { detail };
                    if attempt < max_retries {
                        // 隧道 Connect / SendRequest / 超时：立刻丢弃僵死连接池换新 TCP/TLS 握手
                        self.reset_connection_pool();
                        continue;
                    }
                    return Err(last_err);
                }
            };

            let status = resp.status().as_u16();
            let resp_headers = resp.headers().clone();
            let text = match resp.text().await {
                Ok(t) => t,
                Err(e) => {
                    let detail = sanitize_network_error(&e.to_string());
                    last_err = ProtocolError::Network { detail };
                    if attempt < max_retries {
                        self.reset_connection_pool();
                        continue;
                    }
                    return Err(last_err);
                }
            };

            if Self::is_cf_challenge(status, &resp_headers, &text) {
                return Err(ProtocolError::CloudflareChallenge {
                    http_status: Some(status),
                    detail: String::new(),
                });
            }

            // 上游 502/503/504 临时网关抖动（已排除 CF 盾），自动短退避重试
            if matches!(status, 502 | 503 | 504) && attempt < max_retries {
                self.reset_connection_pool();
                last_err = ProtocolError::Network {
                    detail: format!("上游网关临时波动 (HTTP {status})"),
                };
                continue;
            }

            return Ok((status, resp_headers, text));
        }

        Err(last_err)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_network_error_redacts_tokens_and_proxy_passwords() {
        let raw_pickup = "error sending request for url (https://remail.best/v1/pickup?email=a%40b.com&token=st_secret_12345): timed out";
        let sanitized = sanitize_network_error(raw_pickup);
        assert!(!sanitized.contains("st_secret_12345"), "sanitized={sanitized}");
        assert!(sanitized.contains("token=***"));
        assert!(sanitized.contains("连接或读取超时"));

        let raw_proxy = "client error (ProxyConnect) for socks5h://alice:mySuperPass@us.arxlabs.io:3010";
        let sanitized_proxy = sanitize_network_error(raw_proxy);
        assert!(!sanitized_proxy.contains("mySuperPass"), "sanitized_proxy={sanitized_proxy}");
        assert!(sanitized_proxy.contains("socks5h://***@us.arxlabs.io:3010"));
        assert!(sanitized_proxy.contains("代理网关握手失败"));
    }
}
