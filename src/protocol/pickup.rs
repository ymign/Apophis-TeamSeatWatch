use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;
use wreq::Client;
use wreq_util::{Emulation, Platform, Profile};

use crate::models::normalize_pickup_url;
use crate::protocol::{BROWSER_AUTH_UA, ProtocolError, sanitize_network_error};

const DEFAULT_CF_API: &str = "https://mail-api.shaosiming.online";

/// 标准化后的单封取件邮件摘要（用于防旧码过滤与 OpenAI 6 位 OTP 提取）。
#[derive(Debug, Clone)]
pub struct PickupMessage {
    pub fingerprint: String,
    pub timestamp_sec: Option<i64>,
    pub sender: String,
    pub subject: String,
    pub explicit_code: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone)]
enum PickupAdapter {
    /// Remail 平台（https://remail.best/pickup?email=...&token=... -> GET /v1/pickup）
    Remail {
        origin: String,
        email: String,
        token: String,
    },
    /// Cloudflare Temp Email 便携取件链接（?token=<3段JWT> -> GET /api/parsed_mails & /api/mails）
    CfTempJwt { api_base: String, jwt: String },
    /// Hash 片段 JSON 中转站（#email=...&key=... -> GET /api/pickup/messages Bearer <key>）
    HashJsonRelay {
        origin: String,
        email: String,
        key: String,
    },
    /// 通用直接取件链接（直接 GET JSON 或 HTML 页面提取 OpenAI 6 位 OTP）
    GenericDirect { url: String, is_api_path: bool },
}

/// 绑定单次登录流程的邮箱取件会话：
/// - 发码前先拍摄基线快照，记录已有邮件指纹与发码时间戳，杜绝误读历史旧验证码；
/// - 轮询时优先按时间倒序筛选 OpenAI 验证码邮件，绝不在日志/错误中泄露取件 Token 或验证码明文。
pub struct PickupSession {
    client: Client,
    adapter: PickupAdapter,
    pub host_label: String,
    seen_fingerprints: HashSet<String>,
    issued_after_sec: i64,
}

impl PickupSession {
    #[allow(dead_code)]
    pub fn new(account_email: &str, raw_pickup_url: &str) -> Result<Self, ProtocolError> {
        Self::new_with_proxy(account_email, raw_pickup_url, None)
    }

    pub fn new_with_proxy(
        account_email: &str,
        raw_pickup_url: &str,
        sys_proxy_url: Option<String>,
    ) -> Result<Self, ProtocolError> {
        let normalized = normalize_pickup_url(raw_pickup_url).map_err(|msg| ProtocolError::Other {
            code: "invalid_pickup_url",
            http_status: None,
            message: msg,
        })?;
        let parsed = Url::parse(&normalized).map_err(|_| ProtocolError::Other {
            code: "invalid_pickup_url",
            http_status: None,
            message: "取件 URL 解析失败".into(),
        })?;
        let host_label = parsed.host_str().unwrap_or("pickup").to_ascii_lowercase();
        let adapter = detect_adapter(&parsed, account_email);

        let mut builder = Client::builder()
            .emulation(
                Emulation::builder()
                    .profile(Profile::Chrome142)
                    .platform(Platform::Windows)
                    .build(),
            )
            // 强制 IPv4 栈与短空闲连接回收，防止 Windows + V4 TUN 场景下取件域名因 IPv6 黑洞或僵死连接卡死
            .local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
            .tcp_nodelay(true)
            .tcp_keepalive(Some(Duration::from_secs(15)))
            .pool_idle_timeout(Some(Duration::from_secs(15)))
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(16));
        if let Some(sys_proxy) = sys_proxy_url {
            if let Ok(proxy) = wreq::Proxy::all(&sys_proxy) {
                builder = builder.proxy(proxy);
            }
        }
        let client = builder.build().map_err(|e| ProtocolError::Other {
            code: "pickup_client_failed",
            http_status: None,
            message: format!("初始化取件客户端失败: {e}"),
        })?;

        Ok(Self {
            client,
            adapter,
            host_label,
            seen_fingerprints: HashSet::new(),
            issued_after_sec: Utc::now().timestamp(),
        })
    }

    /// 发码前记录基线：将当前收件箱内已有的历史邮件指纹全部标记为已见。
    pub async fn snapshot_baseline(&mut self) {
        self.issued_after_sec = Utc::now().timestamp();
        if let Ok(messages) = self.fetch_messages().await {
            for msg in messages {
                self.seen_fingerprints.insert(msg.fingerprint);
            }
        }
    }

    /// 在重发 OTP 前刷新本轮基准时间（保留已消费指纹，防止读回上一轮被拒的旧码）。
    pub fn mark_otp_requested(&mut self) {
        self.issued_after_sec = Utc::now().timestamp();
    }

    /// 轮询取件接口，等待本轮新到达的 OpenAI 6 位邮箱验证码。
    pub async fn wait_for_otp(&mut self, timeout: Duration) -> Result<String, ProtocolError> {
        let start = Instant::now();
        let deadline = start + timeout;
        let mut last_err = String::new();
        let mut failures: u32 = 0;

        while Instant::now() < deadline {
            match self.fetch_messages().await {
                Ok(mut messages) => {
                    failures = 0;
                    last_err.clear();
                    // 按到达时间从新到旧排序，优先检查最新邮件
                    messages.sort_by(|a, b| {
                        b.timestamp_sec
                            .unwrap_or(0)
                            .cmp(&a.timestamp_sec.unwrap_or(0))
                    });

                    let cutoff = self.issued_after_sec - 45;
                    for msg in messages {
                        if self.seen_fingerprints.contains(&msg.fingerprint) {
                            continue;
                        }
                        if let Some(ts) = msg.timestamp_sec {
                            if ts > 0 && ts < cutoff {
                                self.seen_fingerprints.insert(msg.fingerprint);
                                continue;
                            }
                        }
                        if !looks_like_openai_message(&msg) {
                            continue;
                        }
                        if let Some(code) = extract_message_otp(&msg) {
                            self.seen_fingerprints.insert(msg.fingerprint);
                            return Ok(code);
                        }
                    }
                }
                Err(FetchError::Fatal(msg)) => {
                    return Err(ProtocolError::Other {
                        code: "pickup_rejected",
                        http_status: None,
                        message: format!("取件服务({})拒绝访问: {msg}", self.host_label),
                    });
                }
                Err(FetchError::Retryable { msg, retry_after }) => {
                    failures = failures.saturating_add(1);
                    last_err = msg;
                    if let Some(wait) = retry_after {
                        let remain = deadline.saturating_duration_since(Instant::now());
                        if !remain.is_zero() {
                            tokio::time::sleep(wait.min(remain).min(Duration::from_secs(15))).await;
                        }
                        continue;
                    }
                }
            }

            let remain = deadline.saturating_duration_since(Instant::now());
            if remain.is_zero() {
                break;
            }
            let elapsed = start.elapsed().as_secs();
            let base_ms = if elapsed < 10 {
                1600
            } else if elapsed < 35 {
                2600
            } else {
                4000
            };
            let backoff_ms = if failures > 0 {
                (1500u64 << failures.min(3)).min(8000)
            } else {
                0
            };
            let sleep_dur = Duration::from_millis(base_ms.max(backoff_ms)).min(remain);
            tokio::time::sleep(sleep_dur).await;
        }

        let detail = if last_err.is_empty() {
            format!(
                "等待邮箱验证码超时（{}s，取件源 {} 暂未收到 OpenAI 新验证码）",
                timeout.as_secs(),
                self.host_label
            )
        } else {
            format!(
                "等待邮箱验证码超时（{}s，取件源 {} 末次异常: {}）",
                timeout.as_secs(),
                self.host_label,
                last_err
            )
        };
        Err(ProtocolError::Other {
            code: "email_otp_timeout",
            http_status: None,
            message: detail,
        })
    }

    async fn fetch_messages(&self) -> Result<Vec<PickupMessage>, FetchError> {
        match &self.adapter {
            PickupAdapter::Remail {
                origin,
                email,
                token,
            } => {
                let mut api_url = Url::parse(&format!("{origin}/v1/pickup"))
                    .map_err(|_| FetchError::Fatal("Remail 取件基地址无效".into()))?;
                api_url
                    .query_pairs_mut()
                    .append_pair("email", email)
                    .append_pair("token", token);
                let text = self.http_get_text(api_url.as_str(), &[], true).await?;
                parse_json_messages(&text)
            }
            PickupAdapter::CfTempJwt { api_base, jwt } => {
                let auth = format!("Bearer {jwt}");
                let headers = [("Authorization", auth.as_str())];
                for path in ["/api/parsed_mails?limit=20&offset=0", "/api/mails?limit=20&offset=0"] {
                    let url = format!("{api_base}{path}");
                    if let Ok(text) = self.http_get_text(&url, &headers, true).await {
                        if let Ok(msgs) = parse_json_messages(&text) {
                            if !msgs.is_empty() {
                                return Ok(msgs);
                            }
                        }
                    }
                }
                Ok(Vec::new())
            }
            PickupAdapter::HashJsonRelay { origin, email, key } => {
                let api_url = format!("{origin}/api/pickup/messages?limit=20");
                let auth = format!("Bearer {key}");
                let headers = [
                    ("Authorization", auth.as_str()),
                    ("X-Mailbox-Email", email.as_str()),
                ];
                match self.http_get_text(&api_url, &headers, true).await {
                    Ok(text) => parse_json_messages(&text),
                    Err(FetchError::Retryable { .. }) => {
                        // 回退 POST JSON 模式（兼容 {email, access_key, key, limit} 中转站）
                        let post_url = format!("{origin}/api/pickup/messages");
                        let payload = serde_json::json!({
                            "email": email,
                            "access_key": key,
                            "key": key,
                            "limit": 20,
                        });
                        let resp = self
                            .client
                            .post(&post_url)
                            .header("Accept", "application/json, text/plain, */*")
                            .header("Content-Type", "application/json")
                            .header("User-Agent", BROWSER_AUTH_UA)
                            .body(payload.to_string())
                            .send()
                            .await
                            .map_err(|e| {
                                FetchError::retryable(format!(
                                    "网络请求失败: {}",
                                    sanitize_network_error(&e.to_string())
                                ))
                            })?;
                        let status = resp.status().as_u16();
                        let text = resp.text().await.map_err(|e| {
                            FetchError::retryable(format!(
                                "读取响应失败: {}",
                                sanitize_network_error(&e.to_string())
                            ))
                        })?;
                        if !(200..300).contains(&status) {
                            return Err(classify_pickup_http_error(status, None));
                        }
                        parse_json_messages(&text)
                    }
                    Err(other) => Err(other),
                }
            }
            PickupAdapter::GenericDirect { url, is_api_path } => {
                let fetch_url = if *is_api_path {
                    url.clone()
                } else {
                    append_history_query(url)
                };
                let text = self.http_get_text(&fetch_url, &[], *is_api_path).await?;
                let trimmed = text.trim();
                if trimmed.starts_with('{') || trimmed.starts_with('[') {
                    parse_json_messages(trimmed)
                } else {
                    Ok(parse_html_messages(trimmed))
                }
            }
        }
    }

    async fn http_get_text(
        &self,
        url: &str,
        extra_headers: &[(&str, &str)],
        prefer_json: bool,
    ) -> Result<String, FetchError> {
        let accept = if prefer_json {
            "application/json, text/plain, */*"
        } else {
            "text/html,application/xhtml+xml,application/json,*/*;q=0.8"
        };
        let mut req = self
            .client
            .get(url)
            .header("Accept", accept)
            .header("Cache-Control", "no-cache")
            .header("User-Agent", BROWSER_AUTH_UA);
        for (k, v) in extra_headers {
            req = req.header(*k, *v);
        }
        let resp = req.send().await.map_err(|e| {
            FetchError::retryable(format!(
                "连接取件服务失败: {}",
                sanitize_network_error(&e.to_string())
            ))
        })?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let text = resp.text().await.map_err(|e| {
            FetchError::retryable(format!(
                "读取取件响应失败: {}",
                sanitize_network_error(&e.to_string())
            ))
        })?;

        if !(200..300).contains(&status) {
            return Err(classify_pickup_http_error(status, retry_after));
        }
        Ok(text)
    }
}

#[derive(Debug)]
enum FetchError {
    Fatal(String),
    Retryable {
        msg: String,
        retry_after: Option<Duration>,
    },
}

impl FetchError {
    fn retryable(msg: String) -> Self {
        Self::Retryable {
            msg,
            retry_after: None,
        }
    }
}

fn classify_pickup_http_error(status: u16, retry_after: Option<Duration>) -> FetchError {
    match status {
        401 | 403 => FetchError::Fatal(format!("取件凭证无效或无权访问 (HTTP {status})")),
        429 => FetchError::Retryable {
            msg: "取件接口触发限流 (HTTP 429)".into(),
            retry_after: Some(retry_after.unwrap_or(Duration::from_secs(4))),
        },
        404 | 408 | 500..=599 => FetchError::Retryable {
            msg: format!("取件接口暂不可用 (HTTP {status})"),
            retry_after: None,
        },
        _ => FetchError::Retryable {
            msg: format!("取件接口返回异常 HTTP {status}"),
            retry_after: None,
        },
    }
}

fn detect_adapter(parsed: &Url, account_email: &str) -> PickupAdapter {
    let origin = format!(
        "{}://{}{}",
        parsed.scheme(),
        parsed.host_str().unwrap_or(""),
        parsed.port().map(|p| format!(":{p}")).unwrap_or_default()
    );
    let path_lc = parsed.path().trim_end_matches('/').to_ascii_lowercase();
    let query_map: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.into_owned()))
        .collect();
    let find_q = |name: &str| -> Option<String> {
        query_map
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    // 1. Remail 标准取件链接：https://remail.best/pickup?email=...&token=... 或 /v1/pickup
    let host_lc = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if (host_lc == "remail.best" || path_lc == "/pickup" || path_lc == "/v1/pickup")
        && find_q("token").or_else(|| find_q("key")).is_some()
    {
        let token = find_q("token").or_else(|| find_q("key")).unwrap_or_default();
        let email = find_q("email")
            .unwrap_or_else(|| account_email.trim().to_string())
            .to_ascii_lowercase();
        if !looks_like_jwt(&token) {
            return PickupAdapter::Remail {
                origin,
                email,
                token,
            };
        }
    }

    // 2. CF Temp Email 便携链接（?token=<3段JWT>）
    if let Some(tok) = find_q("token") {
        if looks_like_jwt(&tok) {
            let api_base = if host_lc.contains("cf-mail-pickup") {
                DEFAULT_CF_API.to_string()
            } else {
                origin.clone()
            };
            return PickupAdapter::CfTempJwt { api_base, jwt: tok };
        }
    }

    // 3. Hash 片段 JSON 中转（#email=...&key=...）
    if let Some(frag) = parsed.fragment() {
        let frag_pairs: Vec<(String, String)> = url::form_urlencoded::parse(frag.as_bytes())
            .map(|(k, v)| (k.to_ascii_lowercase(), v.into_owned()))
            .collect();
        let f_key = frag_pairs
            .iter()
            .find(|(k, _)| k == "key" || k == "token")
            .map(|(_, v)| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let f_email = frag_pairs
            .iter()
            .find(|(k, _)| k == "email")
            .map(|(_, v)| v.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| account_email.trim().to_ascii_lowercase());
        if let Some(key) = f_key {
            return PickupAdapter::HashJsonRelay {
                origin,
                email: f_email,
                key,
            };
        }
    }

    let is_api_path = path_lc.contains("/api/")
        || path_lc.contains("/openapi/")
        || path_lc.contains("/v1/")
        || find_q("api_key").is_some()
        || find_q("apikey").is_some();

    PickupAdapter::GenericDirect {
        url: parsed.to_string(),
        is_api_path,
    }
}

fn looks_like_jwt(token: &str) -> bool {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.is_empty()) {
        return false;
    }
    URL_SAFE_NO_PAD
        .decode(parts[1])
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|v| v.is_object())
}

fn append_history_query(raw: &str) -> String {
    let Ok(mut u) = Url::parse(raw) else {
        return raw.to_string();
    };
    let existing: HashSet<String> = u.query_pairs().map(|(k, _)| k.into_owned()).collect();
    {
        let mut qp = u.query_pairs_mut();
        if !existing.contains("all") {
            qp.append_pair("all", "1");
        }
        if !existing.contains("n") {
            qp.append_pair("n", "20");
        }
    }
    u.to_string()
}

fn parse_json_messages(raw: &str) -> Result<Vec<PickupMessage>, FetchError> {
    let root: Value = serde_json::from_str(raw)
        .map_err(|_| FetchError::retryable("取件接口未返回合法 JSON".into()))?;

    // 兼容直接返回单个验证码的 API（如 {success: true, code: "123456"} 或 {data: {code: "123456"}}）
    if let Some(obj) = root.as_object() {
        if obj.get("success").and_then(Value::as_bool) == Some(false) {
            let code_str = obj.get("code").and_then(Value::as_str).unwrap_or("");
            if matches!(code_str, "no_code" | "waiting" | "pending") {
                return Ok(Vec::new());
            }
        }
        if let Some(direct_code) = extract_explicit_code_from_value(&root) {
            return Ok(vec![PickupMessage {
                fingerprint: format!("direct:{direct_code}"),
                timestamp_sec: None,
                sender: "openai".into(),
                subject: "verification code".into(),
                explicit_code: Some(direct_code),
                body: String::new(),
            }]);
        }
    }

    let array_opt = root
        .as_array()
        .or_else(|| root.get("items").and_then(Value::as_array))
        .or_else(|| root.get("messages").and_then(Value::as_array))
        .or_else(|| root.get("results").and_then(Value::as_array))
        .or_else(|| root.get("mails").and_then(Value::as_array))
        .or_else(|| root.get("emails").and_then(Value::as_array))
        .or_else(|| root.pointer("/data/items").and_then(Value::as_array))
        .or_else(|| root.pointer("/data/messages").and_then(Value::as_array))
        .or_else(|| root.get("data").and_then(Value::as_array));

    let Some(items) = array_opt else {
        return Ok(Vec::new());
    };

    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let id = obj
            .get("id")
            .or_else(|| obj.get("_id"))
            .or_else(|| obj.get("uid"))
            .and_then(|v| match v {
                Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .unwrap_or_else(|| hash_json_value(item));

        let sender = first_str(obj, &["from", "sender", "source", "from_address"]);
        let subject = first_str(obj, &["subject", "title"]);
        let ts = first_timestamp(obj, &["receivedAt", "createdAt", "created_at", "date", "timestamp"]);
        let explicit_code = extract_explicit_code_from_value(item);

        let mut body_parts = Vec::new();
        for key in ["bodyPreview", "preview", "text", "body", "content", "html", "raw"] {
            if let Some(s) = obj.get(key).and_then(Value::as_str).map(str::trim) {
                if !s.is_empty() {
                    body_parts.push(s);
                }
            }
        }

        out.push(PickupMessage {
            fingerprint: id,
            timestamp_sec: ts,
            sender,
            subject,
            explicit_code,
            body: body_parts.join("\n"),
        });
    }

    Ok(out)
}

fn parse_html_messages(html: &str) -> Vec<PickupMessage> {
    let text = html_to_plain_text(html);
    if let Some(code) = extract_otp_from_text(&text) {
        let lower = text.to_ascii_lowercase();
        let sender = if lower.contains("openai") || lower.contains("chatgpt") {
            "openai".to_string()
        } else {
            String::new()
        };
        return vec![PickupMessage {
            fingerprint: format!("html:{code}"),
            timestamp_sec: None,
            sender,
            subject: "html_pickup".into(),
            explicit_code: Some(code),
            body: text,
        }];
    }
    Vec::new()
}

fn extract_explicit_code_from_value(val: &Value) -> Option<String> {
    let obj = val.as_object()?;
    for key in ["verificationCode", "verification_code", "code", "otp"] {
        if let Some(v) = obj.get(key) {
            let candidate = match v {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            if is_six_digits(&candidate) {
                return Some(candidate);
            }
        }
    }
    if let Some(data_val) = obj.get("data") {
        match data_val {
            Value::String(s) if is_six_digits(s.trim()) => return Some(s.trim().to_string()),
            Value::Number(n) => {
                let s = n.to_string();
                if is_six_digits(&s) {
                    return Some(s);
                }
            }
            Value::Object(nested) => {
                for key in ["verificationCode", "verification_code", "code", "otp"] {
                    if let Some(v) = nested.get(key) {
                        let candidate = match v {
                            Value::String(s) => s.trim().to_string(),
                            Value::Number(n) => n.to_string(),
                            _ => String::new(),
                        };
                        if is_six_digits(&candidate) {
                            return Some(candidate);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn first_str(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = obj.get(*k).and_then(Value::as_str).map(str::trim) {
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    String::new()
}

fn first_timestamp(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<i64> {
    for k in keys {
        if let Some(v) = obj.get(*k) {
            if let Some(ts) = parse_timestamp_value(v) {
                return Some(ts);
            }
        }
    }
    None
}

fn parse_timestamp_value(val: &Value) -> Option<i64> {
    match val {
        Value::Number(n) => {
            let raw = n.as_f64()?;
            if !raw.is_finite() || raw <= 0.0 {
                return None;
            }
            Some(if raw > 1e12 { (raw / 1000.0) as i64 } else { raw as i64 })
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Ok(num) = trimmed.parse::<f64>() {
                if num.is_finite() && num > 0.0 {
                    return Some(if num > 1e12 {
                        (num / 1000.0) as i64
                    } else {
                        num as i64
                    });
                }
            }
            if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
                return Some(dt.timestamp());
            }
            if let Ok(dt) = DateTime::parse_from_rfc2822(trimmed) {
                return Some(dt.timestamp());
            }
            None
        }
        _ => None,
    }
}

fn looks_like_openai_message(msg: &PickupMessage) -> bool {
    // 某些直出接口或 Remail 精简对象可能省略 sender/subject 但直接带了 verificationCode
    if msg.explicit_code.is_some() && msg.sender.is_empty() && msg.subject.is_empty() {
        return true;
    }
    let blob = format!("{} {} {}", msg.sender, msg.subject, &msg.body.chars().take(400).collect::<String>())
        .to_ascii_lowercase();
    if blob.trim().is_empty() {
        return msg.explicit_code.is_some();
    }
    const HINTS: &[&str] = &[
        "openai",
        "tm_openai",
        "tm.openai",
        "chatgpt",
        "auth0",
        "verification code",
        "log-in code",
        "one-time",
        "验证码",
        "認証コード",
    ];
    HINTS.iter().any(|h| blob.contains(h))
}

fn extract_message_otp(msg: &PickupMessage) -> Option<String> {
    if let Some(code) = &msg.explicit_code {
        if is_six_digits(code) {
            return Some(code.clone());
        }
    }
    let combined = format!("{}\n\n{}", msg.subject, msg.body);
    extract_otp_from_text(&combined)
}

/// 从邮件主题与正文中安全提取 6 位数字验证码（规避邮箱内数字、时间戳、HTML 色值误判）。
pub fn extract_otp_from_text(raw: &str) -> Option<String> {
    if raw.trim().is_empty() {
        return None;
    }
    // 1. 优先匹配 OpenAI HTML 模板中 <span>123456</span>
    let span_re = Regex::new(r"(?i)<span[^>]*>\s*(\d{6})\s*</span>").expect("valid span regex");
    if let Some(caps) = span_re.captures(raw) {
        if let Some(m) = caps.get(1) {
            return Some(m.as_str().to_string());
        }
    }

    // 2. 清理 HTML 样式/脚本后提取纯文本，剔除邮箱地址与常见时间戳标记
    let plain = if raw.contains('<') && raw.contains('>') {
        html_to_plain_text(raw)
    } else {
        raw.to_string()
    };
    let email_re = Regex::new(r"[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}").expect("email re");
    let ts_re = Regex::new(r"(?:m=\+\d+\.\d+|\bt=\d+\b|#[0-9a-fA-F]{6}\b)").expect("ts re");
    let without_emails = email_re.replace_all(&plain, " ");
    let cleaned = ts_re.replace_all(&without_emails, " ");

    // 3. 匹配独立 6 位数字（前后不可紧邻数字或字母）
    let bytes = cleaned.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i - start == 6 {
                let prev_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
                let next_ok = i == bytes.len() || !bytes[i].is_ascii_alphanumeric();
                if prev_ok && next_ok {
                    return Some(cleaned[start..i].to_string());
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn html_to_plain_text(s: &str) -> String {
    let head_re = Regex::new(r"(?is)<head[^>]*>.*?</head>").expect("head re");
    let style_re = Regex::new(r"(?is)<style[^>]*>.*?</style>").expect("style re");
    let script_re = Regex::new(r"(?is)<script[^>]*>.*?</script>").expect("script re");
    let comment_re = Regex::new(r"(?s)<!--.*?-->").expect("comment re");
    let block_re = Regex::new(r"(?i)</?(?:br|p|div|tr|td|h[1-6]|li)[^>]*>").expect("block re");
    let tag_re = Regex::new(r"<[^>]+>").expect("tag re");

    let s = head_re.replace_all(s, " ");
    let s = style_re.replace_all(&s, " ");
    let s = script_re.replace_all(&s, " ");
    let s = comment_re.replace_all(&s, " ");
    let s = block_re.replace_all(&s, "\n");
    let s = tag_re.replace_all(&s, " ");
    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
}

fn is_six_digits(s: &str) -> bool {
    s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit())
}

fn hash_json_value(val: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(val.to_string().as_bytes());
    hex::encode(&hasher.finalize()[..8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_remail_pickup_url_and_extracts_otp() {
        let url = Url::parse(
            "https://remail.best/pickup?email=child123456%40example.com&token=st_00000000-0000-0000-0000-000000000000",
        )
        .unwrap();
        match detect_adapter(&url, "child123456@example.com") {
            PickupAdapter::Remail {
                origin,
                email,
                token,
            } => {
                assert_eq!(origin, "https://remail.best");
                assert_eq!(email, "child123456@example.com");
                assert_eq!(token, "st_00000000-0000-0000-0000-000000000000");
            }
            other => panic!("expected Remail adapter, got {other:?}"),
        }

        let sample_remail = r#"{
            "items": [
                {
                    "id": "msg_001",
                    "from": "noreply@tm.openai.com",
                    "subject": "Your ChatGPT code is 482913",
                    "receivedAt": "2026-12-29T12:00:00Z",
                    "verificationCode": "482913",
                    "bodyPreview": "Enter this temporary verification code to continue: 482913"
                }
            ]
        }"#;
        let msgs = parse_json_messages(sample_remail).unwrap();
        assert_eq!(msgs.len(), 1);
        assert!(looks_like_openai_message(&msgs[0]));
        assert_eq!(extract_message_otp(&msgs[0]).as_deref(), Some("482913"));
    }

    #[test]
    fn ignores_email_digits_and_hex_colors_when_extracting_otp() {
        let html = r#"<html><head><style>.x{color:#123456;font-size:16px}</style></head>
            <body>Hi child123456@example.com, your OpenAI code is <span>739204</span></body></html>"#;
        assert_eq!(extract_otp_from_text(html).as_deref(), Some("739204"));

        let text = "To: user123456@outlook.com\nColor: #654321\nYour ChatGPT log-in code is 908172.";
        assert_eq!(extract_otp_from_text(text).as_deref(), Some("908172"));
    }

    #[test]
    fn supports_plus_v4_getcode_api_format() {
        let url = Url::parse("http://198.51.100.10:28017/api/plus/v4/getcode?id=demo_user@example.com").unwrap();
        match detect_adapter(&url, "demo_user@example.com") {
            PickupAdapter::GenericDirect { is_api_path, .. } => assert!(is_api_path),
            other => panic!("expected GenericDirect api adapter, got {other:?}"),
        }
        assert!(parse_json_messages(r#"{"success":false,"code":"no_code","retryable":true}"#)
            .unwrap()
            .is_empty());
        let msgs = parse_json_messages(r#"{"success":true,"data":"615294"}"#).unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(extract_message_otp(&msgs[0]).as_deref(), Some("615294"));
    }
}
