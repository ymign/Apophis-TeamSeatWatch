use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rand::RngCore;
use tokio::sync::broadcast;
use url::Url;
use uuid::Uuid;
use wreq::{Client, Proxy, redirect::Policy};
use wreq_util::{Emulation, Platform, Profile};

use crate::crypto::Vault;
use crate::db::{Database, now_iso};
use crate::error::{AppError, AppResult};
use crate::models::{
    ActiveProxyLeaseView, ProxyConfigView, ProxyPublicConfig, ProxySecretPayload, ProxyTestResult,
    SaveProxyConfigRequest, SseEvent,
};

const IP_ECHO_URLS: &[&str] = &[
    "https://api.ipify.org",
    "https://icanhazip.com",
    "https://ifconfig.me/ip",
];

#[derive(Debug, Clone)]
struct ActiveLeaseRecord {
    lease_id: String,
    owner_kind: String,
    account_email: String,
    run_id: Option<String>,
    mode: String,
    session_tag: String,
    /// 供监控展示的脱敏短指纹（如 `exit#a1b2c3d4`）
    exit_fingerprint: String,
    /// 原始 16 位指纹（与 `active_fingerprints` 集合键完全一致，确保 Drop 时准确移除）
    raw_fingerprint: String,
    static_url: Option<String>,
    started_at: String,
    expires_at: Option<String>,
}

#[derive(Default)]
struct RegistryState {
    /// 当前活跃租约表（按 lease_id 索引）
    leases: HashMap<String, ActiveLeaseRecord>,
    /// 当前并发正在占用的公网出口指纹集合，防止同 IP 并发关联风控
    active_fingerprints: HashSet<String>,
    /// 当前并发正在占用的静态代理 URL（避免两条任务撞同一静态代理）
    active_static_urls: HashSet<String>,
    /// 静态列表轮询指针
    static_cursor: usize,
}

/// 按需 Sticky 代理工厂与活跃链路注册表：
/// 每次账号链路启动时毫秒级现拼 Sticky URL，经 1 秒级 HTTP IP-Echo 测通并排重当前活跃 IP，
/// 返回 RAII 租约；账号整条链路跑完释放时自动注销监控并归还并发占用。
#[derive(Clone)]
pub struct ProxyManager {
    db: Database,
    vault: Vault,
    state: Arc<Mutex<RegistryState>>,
    events: broadcast::Sender<SseEvent>,
}

/// 账号专属代理租约（RAII：Drop 时自动释放活跃占用并广播监控更新）。
#[allow(dead_code)]
pub struct StickyLease {
    manager: ProxyManager,
    pub lease_id: String,
    pub mode: String,
    pub proxy_url: Option<String>,
    pub session_tag: String,
    pub exit_fingerprint: String,
    pub display_tag: String,
    pub expires_at: Option<DateTime<Utc>>,
}

impl Drop for StickyLease {
    fn drop(&mut self) {
        self.manager.release(&self.lease_id);
    }
}

impl StickyLease {
    /// 构建绑定在此 Sticky 租约上的 Chrome 指纹 HTTP 客户端（携带独立 CookieJar，不自动重定向）。
    pub fn build_client(&self, jar: Arc<wreq::cookie::Jar>, timeout: Duration) -> Result<Client, String> {
        let mut builder = Client::builder()
            .emulation(
                Emulation::builder()
                    .profile(Profile::Chrome142)
                    .platform(Platform::Windows)
                    .build(),
            )
            .cookie_provider(jar)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(12))
            .timeout(timeout);

        match &self.proxy_url {
            Some(raw) => {
                let proxy = Proxy::all(raw).map_err(|e| format!("代理 URL 无效: {e}"))?;
                builder = builder.proxy(proxy);
            }
            None => {
                builder = builder.no_proxy();
            }
        }

        builder
            .build()
            .map_err(|e| format!("初始化 Chrome TLS 协议客户端失败: {e}"))
    }
}

impl ProxyManager {
    pub fn new(db: Database, vault: Vault, events: broadcast::Sender<SseEvent>) -> Self {
        Self {
            db,
            vault,
            state: Arc::new(Mutex::new(RegistryState::default())),
            events,
        }
    }

    pub fn active_leases(&self) -> Vec<ActiveProxyLeaseView> {
        let guard = self.state.lock().unwrap();
        let mut items: Vec<_> = guard
            .leases
            .values()
            .map(|r| ActiveProxyLeaseView {
                lease_id: r.lease_id.clone(),
                owner_kind: r.owner_kind.clone(),
                account_email: r.account_email.clone(),
                run_id: r.run_id.clone(),
                mode: r.mode.clone(),
                session_tag: r.session_tag.clone(),
                exit_fingerprint: r.exit_fingerprint.clone(),
                started_at: r.started_at.clone(),
                expires_at: r.expires_at.clone(),
            })
            .collect();
        items.sort_by(|a, b| a.started_at.cmp(&b.started_at));
        items
    }

    pub fn active_count(&self) -> usize {
        self.state.lock().unwrap().leases.len()
    }

    fn release(&self, lease_id: &str) {
        let mut guard = self.state.lock().unwrap();
        if let Some(removed) = guard.leases.remove(lease_id) {
            if !removed.raw_fingerprint.is_empty() && removed.mode != "direct" {
                guard.active_fingerprints.remove(&removed.raw_fingerprint);
            }
            if let Some(static_url) = removed.static_url {
                guard.active_static_urls.remove(&static_url);
            }
            drop(guard);
            let _ = self.events.send(SseEvent::ProxyChanged);
        }
    }

    /// 校验并保存代理配置（保留未重新输入的已有密码或模板）。
    pub async fn save_config(&self, req: SaveProxyConfigRequest) -> AppResult<ProxyConfigView> {
        let (old_pub, old_secret, _) = self.db.load_proxy_config().await?;
        let mode = req.mode.trim().to_ascii_lowercase();

        if !matches!(
            mode.as_str(),
            "direct" | "cliproxy" | "b2proxy" | "proxy1024" | "custom_template" | "static_list"
        ) {
            return Err(AppError::bad_request(
                "invalid_proxy_mode",
                "不支持的代理模式",
            ));
        }

        let (default_label, default_host, default_port, min_min, max_min) =
            supplier_defaults(&mode);

        let label = req
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_label)
            .to_string();

        let protocol = req
            .protocol
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(if old_pub.protocol.is_empty() {
                "socks5h"
            } else {
                &old_pub.protocol
            })
            .to_ascii_lowercase();
        if !matches!(protocol.as_str(), "socks5h" | "socks5" | "http" | "https") {
            return Err(AppError::bad_request(
                "invalid_protocol",
                "协议仅支持 socks5h / http / https",
            ));
        }

        let country = req
            .country
            .as_deref()
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "US".to_string());
        let state = req.state.unwrap_or_default().trim().to_string();
        let city = req.city.unwrap_or_default().trim().to_string();
        let session_minutes = req.session_minutes.unwrap_or(60).clamp(min_min, max_min);

        let host = req
            .host
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_host)
            .to_string();
        let port = req.port.unwrap_or(default_port);

        let mut secret = old_secret;

        match mode.as_str() {
            "direct" => {}
            "cliproxy" | "b2proxy" | "proxy1024" => {
                if host.is_empty() || port == 0 {
                    return Err(AppError::bad_request(
                        "invalid_gateway",
                        "请填写有效的代理网关地址与端口",
                    ));
                }
                if let Some(u) = req.username.as_deref().map(str::trim) {
                    if !u.is_empty() {
                        secret.username = u.to_string();
                    }
                }
                if let Some(p) = req.password.as_deref().map(str::trim) {
                    if !p.is_empty() {
                        secret.password = p.to_string();
                    }
                }
                if secret.username.is_empty() || secret.password.is_empty() {
                    return Err(AppError::bad_request(
                        "missing_credentials",
                        "请填写代理用户名与密码",
                    ));
                }
                let country_valid = country == "RAND"
                    || (country.len() >= 2
                        && country.len() <= 32
                        && country
                            .chars()
                            .all(|c| c.is_ascii_uppercase() || c == '_'));
                if !country_valid {
                    return Err(AppError::bad_request(
                        "invalid_country",
                        "国家代码需为 RAND 或 2 位大写字母（支持下划线多选如 US_DE）",
                    ));
                }
            }
            "custom_template" => {
                if let Some(tpl) = req.template_url.as_deref().map(str::trim) {
                    if !tpl.is_empty() {
                        secret.template_url = tpl.to_string();
                    }
                }
                if secret.template_url.trim().is_empty() {
                    return Err(AppError::bad_request(
                        "missing_template",
                        "请填写自定义动态代理模板 URL（支持 {session} 与 {minutes} 占位符）",
                    ));
                }
                // 预演拼出一条样例 URL 校验合法性
                let sample = render_custom_template(&secret.template_url, "sample01", session_minutes)?;
                validate_proxy_url(&sample)?;
            }
            "static_list" => {
                if let Some(raw_list) = req.static_proxies_text.as_deref() {
                    let mut parsed = Vec::new();
                    for (idx, line) in raw_list.lines().enumerate() {
                        let trimmed = line.trim();
                        if trimmed.is_empty() || trimmed.starts_with('#') {
                            continue;
                        }
                        let norm = normalize_proxy_url(trimmed);
                        validate_proxy_url(&norm).map_err(|_| {
                            AppError::bad_request(
                                "invalid_static_proxy",
                                format!("第 {} 行静态代理格式无效", idx + 1),
                            )
                        })?;
                        parsed.push(norm);
                    }
                    secret.static_proxies = parsed;
                }
                if secret.static_proxies.is_empty() {
                    return Err(AppError::bad_request(
                        "empty_static_list",
                        "静态代理列表不能为空，请每行输入一个 HTTP 或 SOCKS5 代理地址",
                    ));
                }
            }
            _ => {}
        }

        let public = ProxyPublicConfig {
            mode,
            label,
            host,
            port,
            protocol,
            country,
            state,
            city,
            session_minutes,
        };

        let view = self.db.save_proxy_config(&public, &secret).await?;
        let _ = self.events.send(SseEvent::ProxyChanged);
        Ok(view)
    }

    /// 1 秒级连通测通（不启动任何浏览器，直接按当前或临时草稿配置生成一条 Sticky 代理并探测公网出口）。
    pub async fn test_connectivity(&self) -> AppResult<ProxyTestResult> {
        let (public, secret, _) = self.db.load_proxy_config().await?;
        let started = Instant::now();

        if public.mode == "direct" {
            match probe_public_ip(None).await {
                Ok(ip) => {
                    let fp = self.vault.exit_fingerprint(&ip);
                    return Ok(ProxyTestResult {
                        ok: true,
                        mode: "direct".into(),
                        session_tag: "direct".into(),
                        exit_fingerprint: Some(format!("exit#{}", &fp[..8])),
                        public_ip_masked: Some(mask_ip(&ip)),
                        latency_ms: started.elapsed().as_millis() as i64,
                        message: "直连公网畅通".into(),
                    });
                }
                Err(err) => {
                    return Ok(ProxyTestResult {
                        ok: false,
                        mode: "direct".into(),
                        session_tag: "direct".into(),
                        exit_fingerprint: None,
                        public_ip_masked: None,
                        latency_ms: started.elapsed().as_millis() as i64,
                        message: format!("直连探测失败: {err}"),
                    });
                }
            }
        }

        let (proxy_url, session_tag) = generate_candidate_url(&public, &secret, 0)?;
        match probe_public_ip(Some(&proxy_url)).await {
            Ok(ip) => {
                let fp = self.vault.exit_fingerprint(&ip);
                Ok(ProxyTestResult {
                    ok: true,
                    mode: public.mode,
                    session_tag,
                    exit_fingerprint: Some(format!("exit#{}", &fp[..8])),
                    public_ip_masked: Some(mask_ip(&ip)),
                    latency_ms: started.elapsed().as_millis() as i64,
                    message: "按需 Sticky 代理生成并测通成功".into(),
                })
            }
            Err(err) => Ok(ProxyTestResult {
                ok: false,
                mode: public.mode,
                session_tag,
                exit_fingerprint: None,
                public_ip_masked: None,
                latency_ms: started.elapsed().as_millis() as i64,
                message: format!("代理测通失败: {err}"),
            }),
        }
    }

    /// 核心方法：为一个母号或子号按需现生成一条独立 Sticky 代理租约，
    /// 经 1 秒级 IP-Echo 测通 + 活跃并发 IP 去重，保证该账号整条链路同一出口走完。
    pub async fn acquire_for_account(
        &self,
        owner_kind: &str,
        account_email: &str,
        run_id: Option<&str>,
    ) -> Result<StickyLease, String> {
        let (public, secret, _) = self
            .db
            .load_proxy_config()
            .await
            .map_err(|e| format!("读取代理配置失败: {e}"))?;

        let lease_id = Uuid::new_v4().to_string();

        if public.mode == "direct" {
            let record = ActiveLeaseRecord {
                lease_id: lease_id.clone(),
                owner_kind: owner_kind.to_string(),
                account_email: account_email.to_string(),
                run_id: run_id.map(str::to_string),
                mode: "direct".to_string(),
                session_tag: "direct".to_string(),
                exit_fingerprint: "local-direct".to_string(),
                raw_fingerprint: String::new(),
                static_url: None,
                started_at: now_iso(),
                expires_at: None,
            };
            self.state
                .lock()
                .unwrap()
                .leases
                .insert(lease_id.clone(), record);
            let _ = self.events.send(SseEvent::ProxyChanged);

            return Ok(StickyLease {
                manager: self.clone(),
                lease_id,
                mode: "direct".into(),
                proxy_url: None,
                session_tag: "direct".into(),
                exit_fingerprint: "local-direct".into(),
                display_tag: "直连".into(),
                expires_at: None,
            });
        }

        // 动态 Sticky 模式最多连续抽签 5 次避开死链或并发重复出口 IP
        let max_attempts = if public.mode == "static_list" {
            secret.static_proxies.len().clamp(1, 8)
        } else {
            5
        };

        let mut last_err = String::from("未能获取到可用代理出口");
        for attempt in 0..max_attempts {
            let (proxy_url, session_tag, is_static) = if public.mode == "static_list" {
                match self.pick_idle_static(&secret.static_proxies) {
                    Some((u, idx)) => (u, format!("static-{}", idx + 1), true),
                    None => {
                        return Err("静态代理列表中所有节点当前都在并发使用中，请增加节点或降低并发".into());
                    }
                }
            } else {
                let (u, tag) = generate_candidate_url(&public, &secret, attempt)
                    .map_err(|e| e.to_string())?;
                (u, tag, false)
            };

            let ip = match probe_public_ip(Some(&proxy_url)).await {
                Ok(ip) => ip,
                Err(err) => {
                    if is_static {
                        self.state.lock().unwrap().active_static_urls.remove(&proxy_url);
                    }
                    // 若是明确的代理认证失败（密码/白名单被拒），立即中止无需盲目重抽 5 次干等
                    if err.contains("认证") || err.contains("HTTP 407") {
                        return Err(format!(
                            "{}（当前网关 {}:{}）",
                            err, public.host, public.port
                        ));
                    }
                    last_err = err;
                    continue;
                }
            };

            let fp = self.vault.exit_fingerprint(&ip);
            let short_fp = format!("exit#{}", &fp[..8]);

            // 原子检查并登记活跃出口指纹（杜绝两个并发账号落到同一住宅出口 IP）
            let registered = {
                let mut guard = self.state.lock().unwrap();
                if guard.active_fingerprints.contains(&fp) {
                    if is_static {
                        guard.active_static_urls.remove(&proxy_url);
                    }
                    false
                } else {
                    guard.active_fingerprints.insert(fp.clone());
                    let expires_dt = if is_static {
                        None
                    } else {
                        Some(Utc::now() + chrono::Duration::minutes(i64::from(public.session_minutes)))
                    };
                    guard.leases.insert(
                        lease_id.clone(),
                        ActiveLeaseRecord {
                            lease_id: lease_id.clone(),
                            owner_kind: owner_kind.to_string(),
                            account_email: account_email.to_string(),
                            run_id: run_id.map(str::to_string),
                            mode: public.mode.clone(),
                            session_tag: session_tag.clone(),
                            exit_fingerprint: short_fp.clone(),
                            raw_fingerprint: fp.clone(),
                            static_url: if is_static { Some(proxy_url.clone()) } else { None },
                            started_at: now_iso(),
                            expires_at: expires_dt.map(|d| d.to_rfc3339()),
                        },
                    );
                    true
                }
            };

            if !registered {
                last_err = format!("抽到重复并发出口 ({short_fp})，已自动重抽新 Session");
                continue;
            }

            let expires_at = if is_static {
                None
            } else {
                Some(Utc::now() + chrono::Duration::minutes(i64::from(public.session_minutes)))
            };
            let _ = self.events.send(SseEvent::ProxyChanged);
            let display_tag = format!("{} · {}", session_tag, short_fp);

            return Ok(StickyLease {
                manager: self.clone(),
                lease_id,
                mode: public.mode,
                proxy_url: Some(proxy_url),
                session_tag,
                exit_fingerprint: short_fp,
                display_tag,
                expires_at,
            });
        }

        Err(format!("按需生成代理连续 {max_attempts} 次未就绪: {last_err}"))
    }

    fn pick_idle_static(&self, list: &[String]) -> Option<(String, usize)> {
        if list.is_empty() {
            return None;
        }
        let mut guard = self.state.lock().unwrap();
        let len = list.len();
        for offset in 0..len {
            let idx = (guard.static_cursor + offset) % len;
            let candidate = &list[idx];
            if !guard.active_static_urls.contains(candidate) {
                guard.active_static_urls.insert(candidate.clone());
                guard.static_cursor = (idx + 1) % len;
                return Some((candidate.clone(), idx));
            }
        }
        None
    }
}

fn supplier_defaults(mode: &str) -> (&'static str, &'static str, u16, u32, u32) {
    match mode {
        "cliproxy" => ("CLIProxy", "us.cliproxy.io", 443, 3, 120),
        "b2proxy" => ("B2Proxy", "us.rrp.bestgo.work", 10000, 5, 180),
        "proxy1024" => ("1024Proxy", "us.1024proxy.io", 3000, 3, 120),
        "custom_template" => ("自定义动态住宅代理", "", 0, 1, 720),
        "static_list" => ("静态代理列表", "", 0, 1, 720),
        _ => ("本机直连", "", 0, 1, 720),
    }
}

fn random_session_key() -> String {
    let mut bytes = [0u8; 6];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// 根据供应商配置即时拼出带独立 Sticky sessionId 的代理 URL（与原版 CLIProxy/B2Proxy/1024Proxy 合约一致，并扩展自定义模板）。
fn generate_candidate_url(
    public: &ProxyPublicConfig,
    secret: &ProxySecretPayload,
    static_idx: usize,
) -> AppResult<(String, String)> {
    match public.mode.as_str() {
        "cliproxy" | "b2proxy" | "proxy1024" => {
            if public.host.is_empty() || public.port == 0 || secret.username.is_empty() || secret.password.is_empty() {
                return Err(AppError::bad_request(
                    "proxy_not_configured",
                    "住宅代理配置不完整，请先在「代理与设置」保存网关与账密",
                ));
            }
            let session = random_session_key();
            let mut user = secret.username.clone();
            if public.mode == "b2proxy" {
                user.push_str("-zone-custom");
            }
            if !public.country.is_empty() && !public.country.eq_ignore_ascii_case("RAND") {
                user.push_str("-region-");
                user.push_str(&public.country);
            }
            if !public.state.is_empty() {
                user.push_str("-st-");
                user.push_str(&public.state);
            }
            if !public.city.is_empty() {
                user.push_str("-city-");
                user.push_str(&public.city);
            }
            if public.mode == "b2proxy" {
                user.push_str(&format!("-session-{session}-sessTime-{}", public.session_minutes));
            } else {
                user.push_str(&format!("-sid-{session}-t-{}", public.session_minutes));
            }
            let mut url = Url::parse(&format!("{}://{}:{}", public.protocol, public.host, public.port))
                .map_err(|_| AppError::bad_request("invalid_gateway", "代理网关地址无效"))?;
            let _ = url.set_username(&user);
            let _ = url.set_password(Some(&secret.password));
            Ok((url.to_string(), format!("sid:{}", &session[..8])))
        }
        "custom_template" => {
            let session = random_session_key();
            let rendered =
                render_custom_template(&secret.template_url, &session, public.session_minutes)?;
            Ok((rendered, format!("sid:{}", &session[..8])))
        }
        "static_list" => {
            if secret.static_proxies.is_empty() {
                return Err(AppError::bad_request(
                    "empty_static_list",
                    "静态代理列表为空",
                ));
            }
            let chosen = &secret.static_proxies[static_idx % secret.static_proxies.len()];
            Ok((chosen.clone(), format!("static-{}", (static_idx % secret.static_proxies.len()) + 1)))
        }
        _ => Err(AppError::bad_request("invalid_proxy_mode", "不支持的代理模式")),
    }
}

fn render_custom_template(template: &str, session: &str, minutes: u32) -> AppResult<String> {
    let rendered = normalize_proxy_url(
        &template
            .trim()
            .replace("{session}", session)
            .replace("{minutes}", &minutes.to_string()),
    );
    validate_proxy_url(&rendered)?;
    Ok(rendered)
}

fn normalize_proxy_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        if let Some((userinfo, host)) = rest.rsplit_once('@') {
            if userinfo.chars().any(char::is_whitespace) {
                let escaped = userinfo
                    .replace(' ', "%20")
                    .replace('\t', "%09");
                return format!("{scheme}://{escaped}@{host}");
            }
        }
    }
    trimmed.to_string()
}

fn validate_proxy_url(raw: &str) -> AppResult<()> {
    let parsed = Url::parse(raw)
        .map_err(|_| AppError::bad_request("invalid_proxy_url", "代理地址 URL 格式无效"))?;
    if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h") {
        return Err(AppError::bad_request(
            "invalid_proxy_scheme",
            "代理协议仅支持 http / https / socks5 / socks5h",
        ));
    }
    if parsed.host_str().is_none() || parsed.port().is_none() {
        return Err(AppError::bad_request(
            "invalid_proxy_host",
            "代理地址必须包含主机名与端口",
        ));
    }
    Ok(())
}

/// 1 秒级轻量 HTTP IP-Echo 测通（不启动任何浏览器），校验代理可用并返回公网出口 IP。
async fn probe_public_ip(proxy_url: Option<&str>) -> Result<String, String> {
    let mut builder = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(5));

    match proxy_url {
        Some(raw) => {
            let proxy = Proxy::all(raw).map_err(|e| format!("代理 URL 解析失败: {e}"))?;
            builder = builder.proxy(proxy);
        }
        None => {
            builder = builder.no_proxy();
        }
    }

    let client = builder
        .build()
        .map_err(|e| format!("创建探测客户端失败: {e}"))?;

    let mut last_err = String::from("出口探测无响应");
    for endpoint in IP_ECHO_URLS {
        match client.get(*endpoint).send().await {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(text) = resp.text().await {
                    let candidate = text.trim();
                    if let Ok(ip) = candidate.parse::<IpAddr>() {
                        if !ip.is_loopback() && !ip.is_unspecified() {
                            return Ok(ip.to_string());
                        }
                    }
                    last_err = "出口返回非公网 IP".into();
                }
            }
            Ok(resp) => {
                let code = resp.status().as_u16();
                if code == 407 {
                    return Err("代理认证被拒绝（HTTP 407），请核对用户名与密码".into());
                }
                last_err = format!("探测端点返回 HTTP {code}");
            }
            Err(err) => {
                let detail = format_error_chain(&err);
                let lower = detail.to_ascii_lowercase();
                if lower.contains("auth")
                    || lower.contains("username")
                    || lower.contains("password")
                    || lower.contains("not acceptable")
                {
                    return Err(format!(
                        "代理认证被拒绝，请检查用户名/密码（注意不要有多余空格）及后台 IP 白名单: {detail}"
                    ));
                }
                last_err = format!("连接代理失败: {detail}");
            }
        }
    }
    Err(last_err)
}

/// 展开完整错误原因链，将底层 SOCKS5 / TLS / TCP 报错清晰透出给日志与前端。
fn format_error_chain(err: &dyn std::error::Error) -> String {
    let mut parts = vec![err.to_string()];
    let mut current = err.source();
    while let Some(src) = current {
        let s = src.to_string();
        if !parts.last().is_some_and(|prev| prev.contains(&s)) {
            parts.push(s);
        }
        current = src.source();
    }
    parts.join(" -> ")
}

fn mask_ip(ip: &str) -> String {
    if let Some((a, rest)) = ip.split_once('.') {
        if let Some((_, d)) = rest.rsplit_once('.') {
            return format!("{a}.*.*.{d}");
        }
    }
    if ip.len() > 8 {
        format!("{}...{}", &ip[..4], &ip[ip.len() - 4..])
    } else {
        "***".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_supplier_sticky_urls() {
        let secret = ProxySecretPayload {
            username: "alice".into(),
            password: "p@ss".into(),
            ..Default::default()
        };
        let pub_cli = ProxyPublicConfig {
            mode: "cliproxy".into(),
            host: "us.cliproxy.io".into(),
            port: 443,
            protocol: "socks5h".into(),
            country: "US".into(),
            state: "CA".into(),
            city: String::new(),
            session_minutes: 60,
            ..Default::default()
        };
        let (url, tag) = generate_candidate_url(&pub_cli, &secret, 0).unwrap();
        assert!(url.starts_with("socks5h://alice-region-US-st-CA-sid-"));
        assert!(url.contains("-t-60:"));
        assert!(tag.starts_with("sid:"));

        let pub_b2 = ProxyPublicConfig {
            mode: "b2proxy".into(),
            host: "us.rrp.bestgo.work".into(),
            port: 10000,
            ..pub_cli
        };
        let (b2_url, _) = generate_candidate_url(&pub_b2, &secret, 0).unwrap();
        assert!(b2_url.contains("alice-zone-custom-region-US-st-CA-session-"));
        assert!(b2_url.contains("-sessTime-60:"));
    }

    #[test]
    fn renders_custom_template() {
        let url = render_custom_template(
            "socks5h://user-sid-{session}-t-{minutes}:secret@proxy.example.com:8000",
            "abc12345",
            90,
        )
        .unwrap();
        assert_eq!(
            url,
            "socks5h://user-sid-abc12345-t-90:secret@proxy.example.com:8000"
        );
    }

    #[tokio::test]
    async fn release_clears_raw_fingerprint_from_active_set() {
        let vault = Vault::from_bytes([5u8; 32]);
        let db = Database::connect_memory(vault.clone()).await;
        let (tx, _) = broadcast::channel::<SseEvent>(16);
        let mgr = ProxyManager::new(db, vault.clone(), tx);

        let fp = vault.exit_fingerprint("203.0.113.99");
        let short_fp = format!("exit#{}", &fp[..8]);
        {
            let mut guard = mgr.state.lock().unwrap();
            guard.active_fingerprints.insert(fp.clone());
            guard.leases.insert(
                "lease-1".into(),
                ActiveLeaseRecord {
                    lease_id: "lease-1".into(),
                    owner_kind: "mother".into(),
                    account_email: "m@example.com".into(),
                    run_id: None,
                    mode: "cliproxy".into(),
                    session_tag: "sid:1234".into(),
                    exit_fingerprint: short_fp,
                    raw_fingerprint: fp.clone(),
                    static_url: None,
                    started_at: now_iso(),
                    expires_at: None,
                },
            );
        }

        assert!(mgr.state.lock().unwrap().active_fingerprints.contains(&fp));
        mgr.release("lease-1");
        assert!(!mgr.state.lock().unwrap().active_fingerprints.contains(&fp));
        assert_eq!(mgr.active_count(), 0);
    }
}
