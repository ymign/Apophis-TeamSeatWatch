use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rand::{RngCore, seq::SliceRandom};
use regex::Regex;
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

/// Cliproxy / ArxLabs 亚太与大洋洲国家列表：自动分流至 `sg.` 入口，避免走 `us.` 入口导致长超时。
const SG_GATEWAY_COUNTRIES: &[&str] = &[
    "JP", "IN", "VN", "ID", "TH", "PH", "MY", "SG", "KR", "TW", "HK", "MO", "CN", "KH", "LA",
    "MM", "BN", "MN", "NP", "PK", "LK", "BD", "KZ", "AU", "NZ",
];

const HOT_COUNTRIES: &[&str] = &["US", "DE", "GB", "CA", "JP", "SG", "IN", "VN", "BR", "NL"];

const IPV4_CACHE_TTL: Duration = Duration::from_secs(60);
const SYS_PROXY_CACHE_TTL: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
struct ActiveLeaseRecord {
    lease_id: String,
    owner_kind: String,
    account_email: String,
    run_id: Option<String>,
    mode: String,
    session_tag: String,
    exit_fingerprint: String,
    raw_fingerprint: String,
    static_url: Option<String>,
    started_at: String,
    expires_at: Option<String>,
}

#[derive(Default)]
struct RegistryState {
    leases: HashMap<String, ActiveLeaseRecord>,
    active_fingerprints: HashSet<String>,
    active_static_urls: HashSet<String>,
    static_cursor: usize,
    /// Windows 双栈 DNS 防护：仅缓存网关 IPv4（60 秒），彻底消除 IPv6 AAAA 解析卡 11 秒导致的 ProxyConnect 超时。
    ipv4_cache: HashMap<(String, u16), (Ipv4Addr, Instant)>,
    /// 本机系统代理（如 v2rayN 127.0.0.1:10808）短缓存（15 秒），避免直连模式遭遇本地 DNS 污染（如 69.63.184.30）或 IPv6 黑洞。
    sys_proxy_cache: Option<(Option<String>, Instant)>,
}

/// 母子分流按需 Sticky 代理引擎（原生移植 yhm-gpt--register 动态代理规则）：
/// - 母号通道默认「本机直连 / v2rayN TUN」，零拨号抖动、单 IP 全程稳定（亦可一键切至本机端口或复用子号动态代理）；
/// - 子号通道默认按需即时生成独立 Sticky 会话，内置 Windows 强制 IPv4 网关预解析 + `us./sg.` 亚太欧美入口自动分流 + `yhm-gpt--register` 模板自动重写。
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
    pub fn build_client(
        &self,
        jar: Arc<wreq::cookie::Jar>,
        timeout: Duration,
    ) -> Result<Client, String> {
        let mut builder = Client::builder()
            .emulation(
                Emulation::builder()
                    .profile(Profile::Chrome142)
                    .platform(Platform::Windows)
                    .build(),
            )
            .cookie_provider(jar)
            .redirect(Policy::none())
            // 强制绑定 IPv4 栈：防止 Windows + v2rayN「V4-绕过大陆」TUN 下解析到 IPv6 AAAA 地址时触发 TCP 黑洞超时
            .local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
            // 代理隧道防僵死调优：禁用 Nagle、短空闲回收防止复用已被 v2rayN/住宅网关静默断掉的 H2 隧道，快速失败交由传输层换新连接秒级自愈
            .tcp_nodelay(true)
            .tcp_keepalive(Some(Duration::from_secs(15)))
            .pool_idle_timeout(Some(Duration::from_secs(15)))
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(20))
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

    /// Windows 强制 IPv4 网关预解析（60s 缓存）：对 socks5h/socks5/http 代理网关替换成已解析的 IPv4，
    /// 彻底绕过 Windows 双栈 IPv6 AAAA 解析 11 秒卡顿，同时 SOCKS5H 仍由远端网关解析目标域名。
    async fn pin_gateway_ipv4(&self, raw_proxy_url: &str) -> (String, Option<String>) {
        let Ok(mut parsed) = Url::parse(raw_proxy_url) else {
            return (raw_proxy_url.to_string(), None);
        };
        if !matches!(parsed.scheme(), "socks5h" | "socks5" | "http") {
            return (raw_proxy_url.to_string(), None);
        }
        let Some(host) = parsed.host_str().map(str::to_string) else {
            return (raw_proxy_url.to_string(), None);
        };
        if host.parse::<IpAddr>().is_ok() {
            return (raw_proxy_url.to_string(), Some(host));
        }
        let port = parsed.port_or_known_default().unwrap_or(80);
        let key = (host.to_ascii_lowercase(), port);

        // 先查 60s 内存缓存
        if let Some(cached_ip) = {
            let guard = self.state.lock().unwrap();
            guard
                .ipv4_cache
                .get(&key)
                .filter(|(_, exp)| *exp > Instant::now())
                .map(|(ip, _)| *ip)
        } {
            let _ = parsed.set_ip_host(IpAddr::V4(cached_ip));
            return (parsed.to_string(), Some(cached_ip.to_string()));
        }

        // 实时解析并提取首个 IPv4 地址（限时 3 秒防系统 DNS 异常卡死）
        let lookup = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::lookup_host((host.as_str(), port)),
        )
        .await;

        if let Ok(Ok(addrs)) = lookup {
            if let Some(ipv4) = addrs.into_iter().find_map(|sa| match sa.ip() {
                IpAddr::V4(v4) => Some(v4),
                IpAddr::V6(_) => None,
            }) {
                self.state
                    .lock()
                    .unwrap()
                    .ipv4_cache
                    .insert(key, (ipv4, Instant::now() + IPV4_CACHE_TTL));
                let _ = parsed.set_ip_host(IpAddr::V4(ipv4));
                return (parsed.to_string(), Some(ipv4.to_string()));
            }
        }

        (raw_proxy_url.to_string(), None)
    }

    /// 校验并保存母子分流代理配置（保留未重新输入的已有密码或模板）。
    pub async fn save_config(&self, req: SaveProxyConfigRequest) -> AppResult<ProxyConfigView> {
        let (old_pub, old_secret, _) = self.db.load_proxy_config().await?;
        let mode = req.mode.trim().to_ascii_lowercase();

        if !matches!(
            mode.as_str(),
            "direct" | "cliproxy" | "b2proxy" | "proxy1024" | "custom_template" | "static_list"
        ) {
            return Err(AppError::bad_request("invalid_proxy_mode", "不支持的子号代理模式"));
        }

        let mother_mode = req
            .mother_mode
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if old_pub.mother_mode.is_empty() {
                    "direct".to_string()
                } else {
                    old_pub.mother_mode.clone()
                }
            });
        if !matches!(
            mother_mode.as_str(),
            "direct" | "local_proxy" | "same_as_child"
        ) {
            return Err(AppError::bad_request(
                "invalid_mother_proxy_mode",
                "母号通道仅支持 direct / local_proxy / same_as_child",
            ));
        }

        let mother_local_proxy = req
            .mother_local_proxy
            .as_deref()
            .map(str::trim)
            .map(str::to_string)
            .unwrap_or_else(|| old_pub.mother_local_proxy.clone());
        let mother_local_proxy = if mother_mode == "local_proxy" {
            let norm = normalize_proxy_url(&mother_local_proxy);
            if norm.is_empty() {
                return Err(AppError::bad_request(
                    "missing_mother_local_proxy",
                    "母号选择本机代理端口时，请填写地址（如 http://127.0.0.1:10808）",
                ));
            }
            validate_proxy_url(&norm)?;
            norm
        } else {
            mother_local_proxy
        };

        // 母号备用本地代理容灾列表（每行一个，如 http://127.0.0.1:10809）
        let mother_fallback_proxies = match req.mother_fallback_proxies_text.as_deref() {
            Some(raw_text) => {
                let mut parsed_list = Vec::new();
                for line in raw_text.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') {
                        continue;
                    }
                    let norm = normalize_proxy_url(trimmed);
                    validate_proxy_url(&norm)?;
                    if !parsed_list.contains(&norm) {
                        parsed_list.push(norm);
                    }
                }
                parsed_list
            }
            None => old_pub.mother_fallback_proxies.clone(),
        };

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
                let country_valid = matches!(
                    country.as_str(),
                    "RAND" | "RANDOM_HOT" | "RANDOM_ALL" | "BENEFIT_ROAM"
                ) || (country.len() >= 2
                    && country.len() <= 48
                    && country
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c == '_' || c == ','));
                if !country_valid {
                    return Err(AppError::bad_request(
                        "invalid_country",
                        "国家代码需为 RAND / RANDOM_HOT 或 2 位大写字母（支持 US_DE / US,DE）",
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
                        "请粘贴 yhm-gpt--register 代理串或自定义动态代理模板 URL",
                    ));
                }
                let sample = route_yhm_proxy_template(
                    &secret.template_url,
                    &country,
                    "sample01",
                    session_minutes,
                )?;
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
            mother_mode,
            mother_local_proxy,
            mother_fallback_proxies,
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

    /// 轻量连通测通：支持 `target = "mother"`（测试母号通道）或 `target = "child"`（默认，测试子号动态代理通道）。
    pub async fn test_connectivity(&self, target: Option<&str>) -> AppResult<ProxyTestResult> {
        let (public, secret, _) = self.db.load_proxy_config().await?;
        let started = Instant::now();

        let testing_mother = matches!(target, Some("mother"));
        if testing_mother {
            match public.mother_mode.as_str() {
                "direct" => {
                    let (sys_proxy, tag) = self.resolve_direct_route("母号").await;
                    return Ok(self
                        .probe_and_format("direct", sys_proxy.as_deref(), &tag, started)
                        .await);
                }
                "local_proxy" => {
                    let (pinned, _) = self.pin_gateway_ipv4(&public.mother_local_proxy).await;
                    return Ok(self
                        .probe_and_format("local_proxy", Some(&pinned), "母号本机代理", started)
                        .await);
                }
                _ => {}
            }
        }

        if public.mode == "direct" {
            let (sys_proxy, tag) = self.resolve_direct_route("子号").await;
            return Ok(self
                .probe_and_format("direct", sys_proxy.as_deref(), &tag, started)
                .await);
        }

        let (proxy_url, session_tag) = generate_candidate_url(&public, &secret, 0)?;
        let (pinned_url, ipv4_hint) = self.pin_gateway_ipv4(&proxy_url).await;
        let mut res = self
            .probe_and_format(&public.mode, Some(&pinned_url), &session_tag, started)
            .await;
        if res.ok {
            if let Some(gw) = ipv4_hint {
                res.message = format!("子号动态 Sticky 代理测通成功（IPv4 网关 {gw}）");
            }
        }
        Ok(res)
    }

    async fn probe_and_format(
        &self,
        mode: &str,
        proxy_url: Option<&str>,
        session_tag: &str,
        started: Instant,
    ) -> ProxyTestResult {
        match probe_public_ip(proxy_url).await {
            Ok(ip) => {
                let fp = self.vault.exit_fingerprint(&ip);
                ProxyTestResult {
                    ok: true,
                    mode: mode.to_string(),
                    session_tag: session_tag.to_string(),
                    exit_fingerprint: Some(format!("exit#{}", &fp[..8])),
                    public_ip_masked: Some(mask_ip(&ip)),
                    latency_ms: started.elapsed().as_millis() as i64,
                    message: if proxy_url.is_none() {
                        "本机直连 / v2rayN TUN (IPv4) 通道畅通".into()
                    } else if mode == "direct" {
                        format!("已自动识别系统代理（{session_tag}），远程 DNS 通道畅通")
                    } else {
                        "代理通道测通成功".into()
                    },
                }
            }
            Err(err) => ProxyTestResult {
                ok: false,
                mode: mode.to_string(),
                session_tag: session_tag.to_string(),
                exit_fingerprint: None,
                public_ip_masked: None,
                latency_ms: started.elapsed().as_millis() as i64,
                message: format!("通道测通失败: {err}"),
            },
        }
    }

    /// 核心方法：按「母号 / 子号」分流策略即时签发账号专属 Sticky 租约：
    /// - 母号默认直连 v2rayN TUN，支持单母号专属固定代理绑定与多端口备用容灾自动故障转移；
    /// - 子号按 `yhm-gpt--register` 动态规则即时生成独立 `sid` + IPv4 网关预解析，不再卡在慢速外部 IP-Echo 探测。
    pub async fn acquire_for_account(
        &self,
        owner_kind: &str,
        account_email: &str,
        run_id: Option<&str>,
    ) -> Result<StickyLease, String> {
        self.acquire_for_account_with_options(owner_kind, account_email, run_id, 0, None)
            .await
    }

    /// 增强版按需代理签发：支持单母号专属绑定代理 (`override_proxy_url`) 以及按重试序号 `attempt` 自动切换备用本地代理节点。
    pub async fn acquire_for_account_with_options(
        &self,
        owner_kind: &str,
        account_email: &str,
        run_id: Option<&str>,
        attempt: usize,
        override_proxy_url: Option<&str>,
    ) -> Result<StickyLease, String> {
        let (public, secret, _) = self
            .db
            .load_proxy_config()
            .await
            .map_err(|e| format!("读取代理配置失败: {e}"))?;

        let lease_id = Uuid::new_v4().to_string();

        // 0. 单母号专属绑定固定代理优先（一母号一固定静态 IP，完全隔离全局通道）
        if let Some(raw_override) = override_proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
            let norm = normalize_proxy_url(raw_override);
            let (pinned, gw) = self.pin_gateway_ipv4(&norm).await;
            let host_port = Url::parse(&norm)
                .ok()
                .and_then(|u| Some(format!("{}:{}", u.host_str()?, u.port_or_known_default()?)))
                .unwrap_or_else(|| "bound-proxy".into());
            let fp_label = gw
                .map(|ip| mask_ip(&ip))
                .unwrap_or_else(|| host_port.clone());
            let display_tag = format!("专属绑定({host_port})");
            self.state.lock().unwrap().leases.insert(
                lease_id.clone(),
                ActiveLeaseRecord {
                    lease_id: lease_id.clone(),
                    owner_kind: owner_kind.to_string(),
                    account_email: account_email.to_string(),
                    run_id: run_id.map(str::to_string),
                    mode: "bound_proxy".to_string(),
                    session_tag: "bound".to_string(),
                    exit_fingerprint: fp_label.clone(),
                    raw_fingerprint: String::new(),
                    static_url: None,
                    started_at: now_iso(),
                    expires_at: None,
                },
            );
            let _ = self.events.send(SseEvent::ProxyChanged);
            return Ok(StickyLease {
                manager: self.clone(),
                lease_id,
                mode: "bound_proxy".into(),
                proxy_url: Some(pinned),
                session_tag: "bound".into(),
                exit_fingerprint: fp_label,
                display_tag,
                expires_at: None,
            });
        }

        // 1. 母号通道分流（支持多端口备用代理自动故障转移：attempt > 0 且配置了备用列表时自动轮切）
        if owner_kind == "mother" {
            if attempt > 0
                && matches!(public.mother_mode.as_str(), "direct" | "local_proxy")
                && !public.mother_fallback_proxies.is_empty()
            {
                let fb_idx = (attempt - 1) % public.mother_fallback_proxies.len();
                let fb_url = &public.mother_fallback_proxies[fb_idx];
                let (pinned, _) = self.pin_gateway_ipv4(fb_url).await;
                let host_port = Url::parse(fb_url)
                    .ok()
                    .and_then(|u| Some(format!("{}:{}", u.host_str()?, u.port_or_known_default()?)))
                    .unwrap_or_else(|| format!("fallback-{}", fb_idx + 1));
                let display_tag = format!("母号备用节点#{}({host_port})", fb_idx + 1);
                self.state.lock().unwrap().leases.insert(
                    lease_id.clone(),
                    ActiveLeaseRecord {
                        lease_id: lease_id.clone(),
                        owner_kind: owner_kind.to_string(),
                        account_email: account_email.to_string(),
                        run_id: run_id.map(str::to_string),
                        mode: "local_proxy".to_string(),
                        session_tag: format!("fb-{}", fb_idx + 1),
                        exit_fingerprint: host_port.clone(),
                        raw_fingerprint: String::new(),
                        static_url: None,
                        started_at: now_iso(),
                        expires_at: None,
                    },
                );
                let _ = self.events.send(SseEvent::ProxyChanged);
                return Ok(StickyLease {
                    manager: self.clone(),
                    lease_id,
                    mode: "local_proxy".into(),
                    proxy_url: Some(pinned),
                    session_tag: format!("fb-{}", fb_idx + 1),
                    exit_fingerprint: host_port,
                    display_tag,
                    expires_at: None,
                });
            }

            match public.mother_mode.as_str() {
                "direct" => {
                    let (sys_proxy, tag) = self.resolve_direct_route("母号").await;
                    return Ok(self.register_direct_lease(
                        lease_id,
                        owner_kind,
                        account_email,
                        run_id,
                        sys_proxy,
                        &tag,
                    ));
                }
                "local_proxy" => {
                    let norm = normalize_proxy_url(&public.mother_local_proxy);
                    if norm.is_empty() {
                        return Err("母号本机代理地址为空，请在「代理与设置」检查".into());
                    }
                    let (pinned, _) = self.pin_gateway_ipv4(&norm).await;
                    let record = ActiveLeaseRecord {
                        lease_id: lease_id.clone(),
                        owner_kind: owner_kind.to_string(),
                        account_email: account_email.to_string(),
                        run_id: run_id.map(str::to_string),
                        mode: "local_proxy".to_string(),
                        session_tag: "local".to_string(),
                        exit_fingerprint: "local-proxy".to_string(),
                        raw_fingerprint: String::new(),
                        static_url: None,
                        started_at: now_iso(),
                        expires_at: None,
                    };
                    self.state.lock().unwrap().leases.insert(lease_id.clone(), record);
                    let _ = self.events.send(SseEvent::ProxyChanged);
                    return Ok(StickyLease {
                        manager: self.clone(),
                        lease_id,
                        mode: "local_proxy".into(),
                        proxy_url: Some(pinned),
                        session_tag: "local".into(),
                        exit_fingerprint: "local-proxy".into(),
                        display_tag: "母号本机代理".into(),
                        expires_at: None,
                    });
                }
                _ => {
                    // same_as_child -> 继续走下方动态代理逻辑
                }
            }
        }

        // 2. 子号通道（或母号显式选择复用子号代理）
        if public.mode == "direct" {
            let (sys_proxy, tag) = self.resolve_direct_route("本机").await;
            return Ok(self.register_direct_lease(
                lease_id,
                owner_kind,
                account_email,
                run_id,
                sys_proxy,
                &tag,
            ));
        }

        // 静态列表模式：从空闲静态节点轮选一个
        if public.mode == "static_list" {
            let Some((chosen_url, idx)) = self.pick_idle_static(&secret.static_proxies) else {
                return Err("静态代理列表中所有节点当前都在并发使用中，请增加节点或降低并发".into());
            };
            let (pinned, gw) = self.pin_gateway_ipv4(&chosen_url).await;
            let session_tag = format!("static-{}", idx + 1);
            let fp_label = gw.unwrap_or_else(|| "static".into());
            let display_tag = format!("{session_tag} · {fp_label}");
            self.state.lock().unwrap().leases.insert(
                lease_id.clone(),
                ActiveLeaseRecord {
                    lease_id: lease_id.clone(),
                    owner_kind: owner_kind.to_string(),
                    account_email: account_email.to_string(),
                    run_id: run_id.map(str::to_string),
                    mode: "static_list".to_string(),
                    session_tag: session_tag.clone(),
                    exit_fingerprint: fp_label.clone(),
                    raw_fingerprint: String::new(),
                    static_url: Some(chosen_url),
                    started_at: now_iso(),
                    expires_at: None,
                },
            );
            let _ = self.events.send(SseEvent::ProxyChanged);
            return Ok(StickyLease {
                manager: self.clone(),
                lease_id,
                mode: "static_list".into(),
                proxy_url: Some(pinned),
                session_tag,
                exit_fingerprint: fp_label,
                display_tag,
                expires_at: None,
            });
        }

        // 动态住宅 Sticky 模式（yhm-gpt--register 同款即时生成 + IPv4 网关预解析，毫秒级签发零外部测通阻塞）
        let (raw_url, session_tag) =
            generate_candidate_url(&public, &secret, 0).map_err(|e| e.to_string())?;
        let (pinned_url, gw_ipv4) = self.pin_gateway_ipv4(&raw_url).await;
        let gw_label = gw_ipv4
            .map(|ip| format!("v4:{}", mask_ip(&ip)))
            .unwrap_or_else(|| "sticky".into());
        let expires_dt = Utc::now() + chrono::Duration::minutes(i64::from(public.session_minutes));
        let display_tag = format!("{session_tag} · {gw_label}");

        self.state.lock().unwrap().leases.insert(
            lease_id.clone(),
            ActiveLeaseRecord {
                lease_id: lease_id.clone(),
                owner_kind: owner_kind.to_string(),
                account_email: account_email.to_string(),
                run_id: run_id.map(str::to_string),
                mode: public.mode.clone(),
                session_tag: session_tag.clone(),
                exit_fingerprint: gw_label.clone(),
                raw_fingerprint: String::new(),
                static_url: None,
                started_at: now_iso(),
                expires_at: Some(expires_dt.to_rfc3339()),
            },
        );
        let _ = self.events.send(SseEvent::ProxyChanged);

        Ok(StickyLease {
            manager: self.clone(),
            lease_id,
            mode: public.mode,
            proxy_url: Some(pinned_url),
            session_tag,
            exit_fingerprint: gw_label,
            display_tag,
            expires_at: Some(expires_dt),
        })
    }

    /// 解析「本机直连 / v2rayN TUN」模式下的最佳出站路径：
    /// - 若系统已开启本机代理（如 v2rayN 默认配置的 127.0.0.1:10808）且端口实测可达，自动走该本机代理，
    ///   由代理核心做远程 DNS 解析，彻底免疫本地 DNS 污染（如 69.63.184.30）与 IPv6 TUN 漏网 12 秒超时；
    /// - 否则使用强制 IPv4 直连（适配纯 TUN 无系统代理场景）。
    async fn resolve_direct_route(&self, role_prefix: &str) -> (Option<String>, String) {
        if let Some(sys_url) = self.detect_active_system_proxy().await {
            let host_port = Url::parse(&sys_url)
                .ok()
                .and_then(|u| Some(format!("{}:{}", u.host_str()?, u.port()?)))
                .unwrap_or_else(|| "sys-proxy".into());
            return (
                Some(sys_url),
                format!("{role_prefix}系统代理({host_port})"),
            );
        }
        (None, format!("{role_prefix}直连(TUN·IPv4)"))
    }

    async fn detect_active_system_proxy(&self) -> Option<String> {
        // 先读 15 秒内存缓存，避免高频调用注册表/端口探测
        if let Some(cached) = {
            let guard = self.state.lock().unwrap();
            guard
                .sys_proxy_cache
                .as_ref()
                .filter(|(_, exp)| *exp > Instant::now())
                .map(|(v, _)| v.clone())
        } {
            return cached;
        }

        let detected = probe_system_proxy_candidate().await;
        self.state.lock().unwrap().sys_proxy_cache =
            Some((detected.clone(), Instant::now() + SYS_PROXY_CACHE_TTL));
        detected
    }

    fn register_direct_lease(
        &self,
        lease_id: String,
        owner_kind: &str,
        account_email: &str,
        run_id: Option<&str>,
        sys_proxy_url: Option<String>,
        display_tag: &str,
    ) -> StickyLease {
        let exit_fp = if sys_proxy_url.is_some() {
            "sys-proxy"
        } else {
            "local-tun-v4"
        };
        let record = ActiveLeaseRecord {
            lease_id: lease_id.clone(),
            owner_kind: owner_kind.to_string(),
            account_email: account_email.to_string(),
            run_id: run_id.map(str::to_string),
            mode: "direct".to_string(),
            session_tag: if sys_proxy_url.is_some() {
                "sys-proxy".to_string()
            } else {
                "direct-v4".to_string()
            },
            exit_fingerprint: exit_fp.to_string(),
            raw_fingerprint: String::new(),
            static_url: None,
            started_at: now_iso(),
            expires_at: None,
        };
        self.state.lock().unwrap().leases.insert(lease_id.clone(), record);
        let _ = self.events.send(SseEvent::ProxyChanged);

        StickyLease {
            manager: self.clone(),
            lease_id,
            mode: "direct".into(),
            proxy_url: sys_proxy_url,
            session_tag: if exit_fp == "sys-proxy" {
                "sys-proxy".into()
            } else {
                "direct-v4".into()
            },
            exit_fingerprint: exit_fp.into(),
            display_tag: display_tag.to_string(),
            expires_at: None,
        }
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
        "cliproxy" => ("CLIProxy / ArxLabs", "us.arxlabs.io", 3010, 3, 120),
        "b2proxy" => ("B2Proxy", "us.rrp.bestgo.work", 10000, 5, 180),
        "proxy1024" => ("1024Proxy", "us.1024proxy.io", 3000, 3, 120),
        "custom_template" => ("yhm 动态代理模板", "", 0, 1, 720),
        "static_list" => ("静态代理列表", "", 0, 1, 720),
        _ => ("本机直连", "", 0, 1, 720),
    }
}

fn random_session_key() -> String {
    let mut bytes = [0u8; 6];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// 按国家自动选择 Cliproxy / ArxLabs 的最佳入口主机（亚太走 `sg.`，欧美走 `us.`）。
pub fn proxy_gateway_host(country: &str, current_host: &str) -> String {
    let cc = country.trim().to_ascii_uppercase();
    let host = current_host.trim();
    if cc.is_empty() || cc == "RAND" {
        return host.to_string();
    }
    let re = Regex::new(r"(?i)^(us|sg)\.(cliproxy\.io|arxlabs\.io)$").expect("valid gateway regex");
    let Some(caps) = re.captures(host) else {
        return host.to_string();
    };
    let domain = caps.get(2).map(|m| m.as_str()).unwrap_or("");
    let desired = if SG_GATEWAY_COUNTRIES.contains(&cc.as_str()) {
        "sg"
    } else {
        "us"
    };
    format!("{desired}.{domain}")
}

/// 解析目标国家（兼容单国代码、RANDOM_HOT / BENEFIT_ROAM、逗号或下划线多国随机抽选）。
pub fn resolve_target_country(raw: &str) -> String {
    let c = raw.trim().to_ascii_uppercase();
    if c.is_empty() || c == "RAND" {
        return String::new();
    }
    let mut rng = rand::thread_rng();
    if matches!(c.as_str(), "RANDOM_HOT" | "RANDOM_ALL" | "HOT") {
        return (*HOT_COUNTRIES.choose(&mut rng).unwrap_or(&"US")).to_string();
    }
    if c == "BENEFIT_ROAM" {
        return (*["US", "JP", "IN", "VN"].choose(&mut rng).unwrap_or(&"US")).to_string();
    }
    if c.contains(',') || c.contains('_') {
        let sep = if c.contains(',') { ',' } else { '_' };
        let valid: Vec<&str> = c
            .split(sep)
            .map(str::trim)
            .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic()))
            .collect();
        if let Some(pick) = valid.choose(&mut rng) {
            return (*pick).to_string();
        }
    }
    c
}

/// 根据供应商配置即时拼出带独立 Sticky sessionId 的代理 URL（融合 yhm-gpt--register 的网关分流与模板重写规则）。
fn generate_candidate_url(
    public: &ProxyPublicConfig,
    secret: &ProxySecretPayload,
    static_idx: usize,
) -> AppResult<(String, String)> {
    match public.mode.as_str() {
        "cliproxy" | "b2proxy" | "proxy1024" => {
            if public.host.is_empty()
                || public.port == 0
                || secret.username.is_empty()
                || secret.password.is_empty()
            {
                return Err(AppError::bad_request(
                    "proxy_not_configured",
                    "子号动态代理配置不完整，请先在「代理与设置」保存网关与账密",
                ));
            }
            let session = random_session_key();
            let chosen_country = resolve_target_country(&public.country);
            let effective_host = proxy_gateway_host(&chosen_country, &public.host);

            let mut user = secret.username.clone();
            if public.mode == "b2proxy" {
                user.push_str("-zone-custom");
            }
            if !chosen_country.is_empty() {
                user.push_str("-region-");
                user.push_str(&chosen_country);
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
                user.push_str(&format!(
                    "-session-{session}-sessTime-{}",
                    public.session_minutes
                ));
            } else {
                user.push_str(&format!("-sid-{session}-t-{}", public.session_minutes));
            }
            let mut url = Url::parse(&format!(
                "{}://{}:{}",
                public.protocol, effective_host, public.port
            ))
            .map_err(|_| AppError::bad_request("invalid_gateway", "代理网关地址无效"))?;
            let _ = url.set_username(&user);
            let _ = url.set_password(Some(&secret.password));
            let tag = if chosen_country.is_empty() {
                format!("sid:{}", &session[..8])
            } else {
                format!("{}:{}", chosen_country, &session[..6])
            };
            Ok((url.to_string(), tag))
        }
        "custom_template" => {
            let session = random_session_key();
            let rendered = route_yhm_proxy_template(
                &secret.template_url,
                &public.country,
                &session,
                public.session_minutes,
            )?;
            Ok((rendered, format!("sid:{}", &session[..8])))
        }
        "static_list" => {
            if secret.static_proxies.is_empty() {
                return Err(AppError::bad_request("empty_static_list", "静态代理列表为空"));
            }
            let chosen = &secret.static_proxies[static_idx % secret.static_proxies.len()];
            Ok((
                chosen.clone(),
                format!("static-{}", (static_idx % secret.static_proxies.len()) + 1),
            ))
        }
        _ => Err(AppError::bad_request("invalid_proxy_mode", "不支持的代理模式")),
    }
}

/// 原生复刻 `yhm-gpt--register/webui/proxy_util.py::route_proxy_country`：
/// 支持显式 `{session}`/`{minutes}` 占位符，也支持直接原样粘贴 `yhm-gpt--register` 动态代理串自动重写国家、会话 ID、时长与 `us./sg.` 入口。
pub fn route_yhm_proxy_template(
    template: &str,
    country_opt: &str,
    session: &str,
    minutes: u32,
) -> AppResult<String> {
    let pre_rendered = normalize_proxy_url(
        &template
            .trim()
            .replace("{session}", session)
            .replace("{minutes}", &minutes.to_string()),
    );
    let mut parsed = Url::parse(&pre_rendered)
        .map_err(|_| AppError::bad_request("invalid_proxy_url", "代理模板 URL 格式无效"))?;
    let cc = resolve_target_country(country_opt);

    let mut username = if parsed.username().contains('%') {
        percent_decode(parsed.username())
    } else {
        parsed.username().to_string()
    };
    let mut password = parsed.password().map(percent_decode).unwrap_or_default();

    let mut changed_user = false;
    let mut effective_country = cc.clone();

    if !username.is_empty() {
        let region_re =
            Regex::new(r"(?i)(-region-)(?:[a-z]{2}(?:_[a-z]{2})*|rand)\b").expect("region re");
        let country_re = Regex::new(r"(?i)(-country-)[a-z]{2}\b").expect("country re");
        let country_us_re = Regex::new(r"(?i)(_country-)[a-z]{2}\b").expect("country_ re");

        if !cc.is_empty() {
            if region_re.is_match(&username) {
                username = region_re
                    .replace_all(&username, format!("${{1}}{cc}"))
                    .into_owned();
                changed_user = true;
            }
            if country_re.is_match(&username) {
                username = country_re
                    .replace_all(&username, format!("${{1}}{cc}"))
                    .into_owned();
                changed_user = true;
            }
            if country_us_re.is_match(&username) {
                let cc_lc = cc.to_ascii_lowercase();
                username = country_us_re
                    .replace_all(&username, format!("${{1}}{cc_lc}"))
                    .into_owned();
                changed_user = true;
            }
        } else if let Some(caps) = region_re.captures(&username) {
            let matched = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            if let Some(after) = matched.to_ascii_uppercase().strip_prefix("-REGION-") {
                let resolved = resolve_target_country(after);
                if !resolved.is_empty() {
                    effective_country = resolved.clone();
                    if after != resolved {
                        username = region_re
                            .replace_all(&username, format!("${{1}}{resolved}"))
                            .into_owned();
                        changed_user = true;
                    }
                }
            }
        }

        let sid_re = Regex::new(r"(?i)(-sid-)[a-z0-9]+\b").expect("sid re");
        let sess_re = Regex::new(r"(?i)(-session-)[a-z0-9]+\b").expect("sess re");
        let sess_us_re = Regex::new(r"(?i)(_session-)[a-z0-9]+\b").expect("sess_ re");

        let mut had_sid = false;
        if sid_re.is_match(&username) {
            username = sid_re
                .replace_all(&username, format!("${{1}}{session}"))
                .into_owned();
            changed_user = true;
            had_sid = true;
        }
        if sess_re.is_match(&username) {
            username = sess_re
                .replace_all(&username, format!("${{1}}{session}"))
                .into_owned();
            changed_user = true;
            had_sid = true;
        }
        if sess_us_re.is_match(&username) {
            username = sess_us_re
                .replace_all(&username, format!("${{1}}{session}"))
                .into_owned();
            changed_user = true;
            had_sid = true;
        }
        if !had_sid && username.to_ascii_lowercase().contains("region-") {
            username.push_str(&format!("-sid-{session}-t-{minutes}"));
            changed_user = true;
        }

        // Cliproxy / ArxLabs 的 Sticky IP 同时要求 -sid- 和 -t- 时长
        let is_cli_gw = parsed.host_str().is_some_and(|h| {
            let l = h.to_ascii_lowercase();
            l.ends_with(".cliproxy.io") || l.ends_with(".arxlabs.io")
        });
        let has_t = Regex::new(r"(?i)-t-\d+(?:-|$)").expect("t re").is_match(&username);
        if is_cli_gw && username.to_ascii_lowercase().contains("-sid-") && !has_t {
            username.push_str(&format!("-t-{minutes}"));
            changed_user = true;
        }
    }

    // 兼容密码形态 prefix-CC-session-ttl
    let mut changed_pass = false;
    if !password.is_empty() {
        let pw_re = Regex::new(r"^(.+)-([A-Za-z]{2})-(\d+)-(\d+[A-Za-z]+)$").expect("pw re");
        if let Some(caps) = pw_re.captures(&password) {
            let routed_cc = if !cc.is_empty() {
                cc.clone()
            } else {
                caps.get(2).unwrap().as_str().to_ascii_uppercase()
            };
            effective_country = routed_cc.clone();
            let numeric_sid: u32 = u32::from_str_radix(&session[..6.min(session.len())], 16)
                .unwrap_or(12_345_678)
                % 89_999_999
                + 10_000_000;
            password = format!(
                "{}-{}-{}-{}",
                caps.get(1).unwrap().as_str(),
                routed_cc,
                numeric_sid,
                caps.get(4).unwrap().as_str()
            );
            changed_pass = true;
        }
    }

    if changed_user {
        let _ = parsed.set_username(&username);
    }
    if changed_pass {
        let _ = parsed.set_password(Some(&password));
    }

    // 按有效国家自动修正 us./sg. 入口
    if let Some(host) = parsed.host_str().map(str::to_string) {
        let new_host = proxy_gateway_host(&effective_country, &host);
        if !new_host.eq_ignore_ascii_case(&host) {
            let _ = parsed.set_host(Some(&new_host));
        }
    }

    let final_url = parsed.to_string();
    validate_proxy_url(&final_url)?;
    Ok(final_url)
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 标准化代理 URL：同时兼容标准 URL、`user:pass@host:port`、`user:pass:host:port` 与 `host:port:user:pass`。
fn normalize_proxy_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        if let Some((userinfo, host)) = rest.rsplit_once('@') {
            if userinfo.chars().any(char::is_whitespace) {
                let escaped = userinfo.replace(' ', "%20").replace('\t', "%09");
                return format!("{scheme}://{escaped}@{host}");
            }
        }
        return trimmed.to_string();
    }
    if trimmed.contains('@') {
        return format!("http://{trimmed}");
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() == 4 {
        // host:port:user:pass
        if parts[1].chars().all(|c| c.is_ascii_digit()) && !parts[1].is_empty() {
            return format!("http://{}:{}@{}:{}", parts[2], parts[3], parts[0], parts[1]);
        }
        // user:pass:host:port
        if parts[3].chars().all(|c| c.is_ascii_digit()) && !parts[3].is_empty() {
            return format!("http://{}:{}@{}:{}", parts[0], parts[1], parts[2], parts[3]);
        }
    }
    format!("http://{trimmed}")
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

/// 轻量 HTTP IP-Echo 测通（供设置页「测通通道」按钮使用），返回公网出口 IP。
async fn probe_public_ip(proxy_url: Option<&str>) -> Result<String, String> {
    let mut builder = Client::builder()
        .redirect(Policy::none())
        .local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(8));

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

/// 探测当前操作系统是否已启用且可达的本机系统代理（如 v2rayN 自动配置的 `127.0.0.1:10808`）。
/// 只有当代理地址有效且 200ms 内 TCP 握手成功时才采用，否则平滑回退纯 IPv4 TUN 直连。
pub(crate) async fn probe_system_proxy_candidate() -> Option<String> {
    let raw = read_env_proxy().or_else(read_windows_system_proxy)?;
    let norm = normalize_proxy_url(&raw);
    let mut parsed = Url::parse(&norm).ok()?;
    let host = parsed.host_str()?.to_string();
    let port = parsed.port()?;
    // 仅自动接管本机回环代理（避免误连不可达的企业远程代理）
    if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        return None;
    }
    let connect_host = if host == "localhost" || host == "::1" {
        "127.0.0.1"
    } else {
        host.as_str()
    };
    let ok = tokio::time::timeout(
        Duration::from_millis(250),
        tokio::net::TcpStream::connect((connect_host, port)),
    )
    .await
    .is_ok_and(|res| res.is_ok());

    if ok {
        let _ = parsed.set_ip_host(IpAddr::V4(Ipv4Addr::LOCALHOST));
        Some(parsed.to_string())
    } else {
        None
    }
}

fn read_env_proxy() -> Option<String> {
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        if let Ok(val) = std::env::var(key) {
            let t = val.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

#[cfg(windows)]
fn read_windows_system_proxy() -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let output = std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut enabled = false;
    let mut server: Option<String> = None;
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 3 {
            if parts[0].eq_ignore_ascii_case("ProxyEnable") {
                enabled = parts[2].eq_ignore_ascii_case("0x1") || parts[2] == "1";
            } else if parts[0].eq_ignore_ascii_case("ProxyServer") {
                server = Some(parts[2..].join(" "));
            }
        }
    }
    if !enabled {
        return None;
    }
    parse_windows_proxy_server(server.as_deref()?)
}

#[cfg(not(windows))]
fn read_windows_system_proxy() -> Option<String> {
    None
}

fn parse_windows_proxy_server(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains('=') {
        return Some(trimmed.to_string());
    }
    // 兼容 `http=127.0.0.1:10808;https=127.0.0.1:10808;socks=127.0.0.1:10809`
    let mut fallback: Option<String> = None;
    for pair in trimmed.split(';') {
        if let Some((proto, addr)) = pair.split_once('=') {
            let p = proto.trim().to_ascii_lowercase();
            let a = addr.trim();
            if a.is_empty() {
                continue;
            }
            if p == "https" {
                return Some(format!("http://{a}"));
            }
            if p == "http" && fallback.is_none() {
                fallback = Some(format!("http://{a}"));
            } else if p == "socks" && fallback.is_none() {
                fallback = Some(format!("socks5h://{a}"));
            }
        }
    }
    fallback
}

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
    crate::protocol::sanitize_network_error(&parts.join(" -> "))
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
    fn generates_supplier_sticky_urls_and_auto_routes_sg_gateway() {
        let secret = ProxySecretPayload {
            username: "alice".into(),
            password: "p@ss".into(),
            ..Default::default()
        };
        let pub_cli = ProxyPublicConfig {
            mother_mode: "direct".into(),
            mother_local_proxy: String::new(),
            mode: "cliproxy".into(),
            host: "us.arxlabs.io".into(),
            port: 3010,
            protocol: "socks5h".into(),
            country: "JP".into(),
            state: String::new(),
            city: String::new(),
            session_minutes: 30,
            ..Default::default()
        };
        let (url, tag) = generate_candidate_url(&pub_cli, &secret, 0).unwrap();
        // JP 应自动分流到 sg.arxlabs.io
        assert!(url.contains("@sg.arxlabs.io:3010"), "url={url}");
        assert!(url.starts_with("socks5h://alice-region-JP-sid-"));
        assert!(url.contains("-t-30:"));
        assert!(tag.starts_with("JP:"));

        let pub_b2 = ProxyPublicConfig {
            mode: "b2proxy".into(),
            host: "us.rrp.bestgo.work".into(),
            port: 10000,
            country: "US".into(),
            state: "CA".into(),
            session_minutes: 60,
            ..pub_cli
        };
        let (b2_url, _) = generate_candidate_url(&pub_b2, &secret, 0).unwrap();
        assert!(b2_url.contains("alice-zone-custom-region-US-st-CA-session-"));
        assert!(b2_url.contains("-sessTime-60:"));
    }

    #[test]
    fn rewrites_yhm_raw_proxy_templates_and_host_port_user_pass() {
        let rendered = route_yhm_proxy_template(
            "socks5h://user-sid-{session}-t-{minutes}:secret@proxy.example.com:8000",
            "",
            "abc12345",
            90,
        )
        .unwrap();
        assert_eq!(
            rendered,
            "socks5h://user-sid-abc12345-t-90:secret@proxy.example.com:8000"
        );

        // 原样粘贴 yhm-gpt--register 的 arxlabs 代理串，自动重写 sid/region 并按 JP 切 sg 网关
        let yhm_raw = "socks5h://demo_user-region-US_DE_SG_BR-sid-auto:pass123@us.arxlabs.io:3010";
        let routed = route_yhm_proxy_template(yhm_raw, "JP", "deadbeef", 30).unwrap();
        assert!(routed.contains("demo_user-region-JP-sid-deadbeef-t-30:pass123@sg.arxlabs.io:3010"), "routed={routed}");

        // 兼容 host:port:user:pass
        let hpu = normalize_proxy_url("us.arxlabs.io:3010:demo_user-region-US:pass123");
        let routed2 = route_yhm_proxy_template(&hpu, "US", "cafe1234", 15).unwrap();
        assert!(routed2.contains("demo_user-region-US-sid-cafe1234-t-15:pass123@us.arxlabs.io:3010"), "routed2={routed2}");
    }

    #[tokio::test]
    async fn mother_direct_while_child_uses_dynamic_sticky_lease() {
        let vault = Vault::from_bytes([5u8; 32]);
        let db = Database::connect_memory(vault.clone()).await;
        let (tx, _) = broadcast::channel::<SseEvent>(16);
        let mgr = ProxyManager::new(db.clone(), vault, tx);

        mgr.save_config(SaveProxyConfigRequest {
            mother_mode: Some("direct".into()),
            mother_local_proxy: None,
            mother_fallback_proxies_text: Some("http://127.0.0.1:10809\nhttp://127.0.0.1:10810".into()),
            mode: "cliproxy".into(),
            label: None,
            host: Some("127.0.0.1".into()),
            port: Some(3010),
            protocol: Some("socks5h".into()),
            country: Some("US".into()),
            state: None,
            city: None,
            session_minutes: Some(30),
            username: Some("demo".into()),
            password: Some("pass".into()),
            template_url: None,
            static_proxies_text: None,
        })
        .await
        .unwrap();

        let mother_lease = mgr
            .acquire_for_account("mother", "m@example.com", None)
            .await
            .unwrap();
        assert_eq!(mother_lease.mode, "direct");
        assert!(
            mother_lease.display_tag.starts_with("母号直连")
                || mother_lease.display_tag.starts_with("母号系统代理"),
            "unexpected tag: {}",
            mother_lease.display_tag
        );

        assert_eq!(
            parse_windows_proxy_server("127.0.0.1:10808").as_deref(),
            Some("127.0.0.1:10808")
        );
        assert_eq!(
            parse_windows_proxy_server("http=127.0.0.1:10808;https=127.0.0.1:10808").as_deref(),
            Some("http://127.0.0.1:10808")
        );

        let child_lease = mgr
            .acquire_for_account("child", "c@example.com", None)
            .await
            .unwrap();
        assert_eq!(child_lease.mode, "cliproxy");
        assert!(child_lease.proxy_url.as_deref().unwrap().contains("demo-region-US-sid-"));
    }
}
