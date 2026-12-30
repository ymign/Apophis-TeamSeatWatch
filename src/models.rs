use serde::{Deserialize, Serialize};

fn default_log_retention_days() -> i64 {
    30
}

fn default_true() -> bool {
    true
}

fn default_sub2_name_prefix() -> String {
    "oauth---".to_string()
}

fn default_sub2_concurrency() -> i64 {
    10
}

fn default_sub2_priority() -> i64 {
    1
}

fn default_sub2_rate_multiplier() -> f64 {
    1.0
}

fn default_sub2_privacy_mode() -> String {
    "training_off".to_string()
}

fn default_sub2_auth_mode() -> String {
    "auto".to_string()
}

/// 持久化在 `app_settings.extra_json` 中的扩展配置（零破坏性向后兼容）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettingsExtra {
    #[serde(default)]
    pub auto_sub2_after_owner: bool,
    #[serde(default)]
    pub auto_refresh_sub2_enabled: bool,
    #[serde(default = "default_log_retention_days")]
    pub log_retention_days: i64,
    #[serde(default = "default_true")]
    pub auto_backup_enabled: bool,
    #[serde(default = "default_sub2_name_prefix")]
    pub sub2_export_name_prefix: String,
    #[serde(default = "default_sub2_concurrency")]
    pub sub2_export_concurrency: i64,
    #[serde(default = "default_sub2_priority")]
    pub sub2_export_priority: i64,
    #[serde(default = "default_sub2_rate_multiplier")]
    pub sub2_export_rate_multiplier: f64,
    #[serde(default = "default_sub2_privacy_mode")]
    pub sub2_export_privacy_mode: String,
    #[serde(default)]
    pub sub2_export_proxy_url: String,
    #[serde(default)]
    pub sub2_export_group_ids: String,
    #[serde(default)]
    pub sub2_api_base_url: String,
}

impl Default for AppSettingsExtra {
    fn default() -> Self {
        Self {
            auto_sub2_after_owner: false,
            auto_refresh_sub2_enabled: false,
            log_retention_days: default_log_retention_days(),
            auto_backup_enabled: true,
            sub2_export_name_prefix: default_sub2_name_prefix(),
            sub2_export_concurrency: default_sub2_concurrency(),
            sub2_export_priority: default_sub2_priority(),
            sub2_export_rate_multiplier: default_sub2_rate_multiplier(),
            sub2_export_privacy_mode: default_sub2_privacy_mode(),
            sub2_export_proxy_url: String::new(),
            sub2_export_group_ids: String::new(),
            sub2_api_base_url: String::new(),
        }
    }
}

/// Sub2API JSON 导出模板参数（由全局设置驱动，导出与直推时实时套用）。
#[derive(Debug, Clone)]
pub struct Sub2ExportTemplate {
    pub name_prefix: String,
    pub concurrency: i64,
    pub priority: i64,
    pub rate_multiplier: f64,
    pub privacy_mode: String,
    pub proxy_url: String,
    pub group_ids: String,
}

impl Default for Sub2ExportTemplate {
    fn default() -> Self {
        Self {
            name_prefix: default_sub2_name_prefix(),
            concurrency: default_sub2_concurrency(),
            priority: default_sub2_priority(),
            rate_multiplier: default_sub2_rate_multiplier(),
            privacy_mode: default_sub2_privacy_mode(),
            proxy_url: String::new(),
            group_ids: String::new(),
        }
    }
}

/// 全局运行参数配置（单行持久化在 app_settings）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    /// 每个空间默认目标邀请子号数（默认 4）
    pub default_seats_per_workspace: i64,
    /// 同时并发运行的母号流水线数（默认 3）
    pub mother_concurrency: i64,
    /// 单空间内并发执行入群的子号数（默认 4）
    pub child_concurrency: i64,
    /// 代理遇超时 / Cloudflare 盾时的最大自动换线重试次数（默认 3）
    pub proxy_max_retries: i64,
    /// 是否开启远程访问密码（仅当非本机访问或手动启用时生效）
    pub remote_auth_enabled: bool,
    /// 是否已设置远程访问密码（不回传哈希）
    pub remote_password_set: bool,
    /// 邀请成 Owner 后是否默认顺带复用同代理热会话完成 Sub2 授权
    #[serde(default)]
    pub auto_sub2_after_owner: bool,
    /// 是否开启后台定时检查并自动续期 48h 内临期 Sub2 Token
    #[serde(default)]
    pub auto_refresh_sub2_enabled: bool,
    /// 执行日志保留天数（默认 30 天，0 表示不自动清理）
    #[serde(default = "default_log_retention_days")]
    pub log_retention_days: i64,
    /// 是否启用每日 SQLite 自动热备份（滚动保留 7 份）
    #[serde(default = "default_true")]
    pub auto_backup_enabled: bool,
    /// Sub2 导出账号命名前缀（默认 `oauth---`）
    #[serde(default = "default_sub2_name_prefix")]
    pub sub2_export_name_prefix: String,
    /// Sub2 导出账号默认并发上限
    #[serde(default = "default_sub2_concurrency")]
    pub sub2_export_concurrency: i64,
    /// Sub2 导出账号默认优先级
    #[serde(default = "default_sub2_priority")]
    pub sub2_export_priority: i64,
    /// Sub2 导出账号默认倍率
    #[serde(default = "default_sub2_rate_multiplier")]
    pub sub2_export_rate_multiplier: f64,
    /// Sub2 导出隐私模式（training_off | default）
    #[serde(default = "default_sub2_privacy_mode")]
    pub sub2_export_privacy_mode: String,
    /// 可选：随 Sub2 JSON 一并附带的默认代理地址（脱敏展示）
    #[serde(default)]
    pub sub2_export_proxy_url: String,
    /// 可选：Sub2API 目标分组 ID 列表（逗号分隔，如 `1,2`）
    #[serde(default)]
    pub sub2_export_group_ids: String,
    /// 可选：Sub2API 站点地址（用于一键直推入池）
    #[serde(default)]
    pub sub2_api_base_url: String,
    /// 是否已加密保存 Sub2API 管理员 Token
    #[serde(default)]
    pub sub2_api_token_set: bool,
}

impl AppSettings {
    pub fn sub2_export_template(&self) -> Sub2ExportTemplate {
        Sub2ExportTemplate {
            name_prefix: self.sub2_export_name_prefix.clone(),
            concurrency: self.sub2_export_concurrency.clamp(1, 500),
            priority: self.sub2_export_priority.clamp(0, 100),
            rate_multiplier: if self.sub2_export_rate_multiplier.is_finite()
                && self.sub2_export_rate_multiplier > 0.0
            {
                self.sub2_export_rate_multiplier
            } else {
                1.0
            },
            privacy_mode: if self.sub2_export_privacy_mode.trim().is_empty() {
                default_sub2_privacy_mode()
            } else {
                self.sub2_export_privacy_mode.trim().to_string()
            },
            proxy_url: self.sub2_export_proxy_url.trim().to_string(),
            group_ids: self.sub2_export_group_ids.trim().to_string(),
        }
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        let extra = AppSettingsExtra::default();
        Self {
            default_seats_per_workspace: 4,
            mother_concurrency: 3,
            child_concurrency: 4,
            proxy_max_retries: 3,
            remote_auth_enabled: false,
            remote_password_set: false,
            auto_sub2_after_owner: extra.auto_sub2_after_owner,
            auto_refresh_sub2_enabled: extra.auto_refresh_sub2_enabled,
            log_retention_days: extra.log_retention_days,
            auto_backup_enabled: extra.auto_backup_enabled,
            sub2_export_name_prefix: extra.sub2_export_name_prefix,
            sub2_export_concurrency: extra.sub2_export_concurrency,
            sub2_export_priority: extra.sub2_export_priority,
            sub2_export_rate_multiplier: extra.sub2_export_rate_multiplier,
            sub2_export_privacy_mode: extra.sub2_export_privacy_mode,
            sub2_export_proxy_url: extra.sub2_export_proxy_url,
            sub2_export_group_ids: extra.sub2_export_group_ids,
            sub2_api_base_url: extra.sub2_api_base_url,
            sub2_api_token_set: false,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettingsRequest {
    pub default_seats_per_workspace: i64,
    pub mother_concurrency: i64,
    pub child_concurrency: i64,
    pub proxy_max_retries: i64,
    pub remote_auth_enabled: Option<bool>,
    pub remote_password: Option<String>,
    pub auto_sub2_after_owner: Option<bool>,
    pub auto_refresh_sub2_enabled: Option<bool>,
    pub log_retention_days: Option<i64>,
    pub auto_backup_enabled: Option<bool>,
    pub sub2_export_name_prefix: Option<String>,
    pub sub2_export_concurrency: Option<i64>,
    pub sub2_export_priority: Option<i64>,
    pub sub2_export_rate_multiplier: Option<f64>,
    pub sub2_export_privacy_mode: Option<String>,
    pub sub2_export_proxy_url: Option<String>,
    pub sub2_export_group_ids: Option<String>,
    pub sub2_api_base_url: Option<String>,
    pub sub2_api_token: Option<String>,
    #[serde(default)]
    pub clear_sub2_api_token: bool,
}

fn default_mother_proxy_mode() -> String {
    "direct".to_string()
}

/// 代理模式配置（不包含明文密码返回给前端）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfigView {
    /// 母号通道：direct（默认，走本机直连/v2rayN TUN）| local_proxy | same_as_child
    pub mother_mode: String,
    /// 母号本机代理地址（仅 mother_mode = local_proxy 时使用，如 http://127.0.0.1:10808）
    pub mother_local_proxy: String,
    /// 母号多端口/多节点备用本地代理列表（遇连接超时或 Cloudflare 限流自动故障转移）
    #[serde(default)]
    pub mother_fallback_proxies: Vec<String>,
    /// 子号通道：direct | cliproxy | b2proxy | proxy1024 | custom_template | static_list
    pub mode: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    /// socks5h | http | https
    pub protocol: String,
    pub country: String,
    pub state: String,
    pub city: String,
    pub session_minutes: u32,
    pub username: String,
    pub password_set: bool,
    /// 自定义动态模板（支持 yhm-gpt--register 原样代理串或 {session}/{minutes}），回传时隐藏密码段
    pub template_masked: String,
    pub template_set: bool,
    /// 静态代理条数
    pub static_count: usize,
    pub updated_at: String,
}

/// 代理配置内部完整载荷（解密后仅后端内存使用）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySecretPayload {
    pub username: String,
    pub password: String,
    pub template_url: String,
    pub static_proxies: Vec<String>,
}

/// 代理公开配置（明文存入 config_json）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyPublicConfig {
    #[serde(default = "default_mother_proxy_mode")]
    pub mother_mode: String,
    #[serde(default)]
    pub mother_local_proxy: String,
    #[serde(default)]
    pub mother_fallback_proxies: Vec<String>,
    pub mode: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub protocol: String,
    pub country: String,
    pub state: String,
    pub city: String,
    pub session_minutes: u32,
}

impl Default for ProxyPublicConfig {
    fn default() -> Self {
        Self {
            mother_mode: default_mother_proxy_mode(),
            mother_local_proxy: String::new(),
            mother_fallback_proxies: Vec::new(),
            mode: "direct".to_string(),
            label: "本机直连".to_string(),
            host: String::new(),
            port: 0,
            protocol: "socks5h".to_string(),
            country: "US".to_string(),
            state: String::new(),
            city: String::new(),
            session_minutes: 60,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProxyConfigRequest {
    pub mother_mode: Option<String>,
    pub mother_local_proxy: Option<String>,
    pub mother_fallback_proxies_text: Option<String>,
    pub mode: String,
    pub label: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub protocol: Option<String>,
    pub country: Option<String>,
    pub state: Option<String>,
    pub city: Option<String>,
    pub session_minutes: Option<u32>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub template_url: Option<String>,
    pub static_proxies_text: Option<String>,
}

/// 代理 1 秒级连通测通结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyTestResult {
    pub ok: bool,
    pub mode: String,
    pub session_tag: String,
    pub exit_fingerprint: Option<String>,
    pub public_ip_masked: Option<String>,
    pub latency_ms: i64,
    pub message: String,
}

/// 实时活跃 Sticky 代理链路监控项。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveProxyLeaseView {
    pub lease_id: String,
    pub owner_kind: String, // mother | child
    pub account_email: String,
    pub run_id: Option<String>,
    pub mode: String,
    pub session_tag: String,
    pub exit_fingerprint: String,
    pub started_at: String,
    pub expires_at: Option<String>,
}

/// 空间内单个成员或待接受邀请的持久化摘要（供已发现空间免同步直接查看与移除成员）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceMemberSummary {
    #[serde(default)]
    pub member_id: String,
    pub email: String,
    pub role: String,
    pub seat_type: String,
    pub status: String,
}

/// 持久化在 SQLite 中的完整空间快照（无敏感凭据），已发现空间可直接秒开查看，无需重新联网同步。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshotCache {
    pub synced_at: String,
    pub subscription_active: bool,
    #[serde(default)]
    pub active_until: Option<String>,
    pub seat_limit: i64,
    pub seat_used: i64,
    /// OpenAI 平台冻结/暂缓席位（`seat_capacity[default].held`，历史快照缺省为 0）
    #[serde(default)]
    pub held_seats_default: i64,
    pub pending_invites_default: i64,
    pub remaining_default_seats: i64,
    pub members: Vec<WorkspaceMemberSummary>,
    pub invites: Vec<WorkspaceMemberSummary>,
}

/// 母号名下单个已发现空间的精简信息（直接展示在母号管理页）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MotherWorkspaceSummary {
    pub run_id: String,
    pub platform_workspace_id: String,
    pub name: String,
    pub role: String,
    pub seat_used: Option<i64>,
    pub seat_limit: Option<i64>,
    pub member_count: Option<i64>,
    /// 总暂缓席位（平台暂缓 held + 待接受邀请）
    pub pending_invites_count: Option<i64>,
    /// 其中 OpenAI 平台暂缓锁定席位（held）
    pub held_seats_count: Option<i64>,
    /// 官方真实可分配空位（已扣除在籍、平台暂缓与待接受邀请）
    pub remaining_seats: Option<i64>,
    pub subscription_active: Option<bool>,
    pub active_until: Option<String>,
    pub synced_at: Option<String>,
    pub owner_count: i64,
    pub target_count: i64,
    pub invited_count: i64,
    pub failed_count: i64,
    pub status: String,
    pub error_code: Option<String>,
    pub error_msg: Option<String>,
}

/// 母号池视图（不暴露密码、2FA 与取件 URL 明文）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MotherAccountView {
    pub id: String,
    pub email: String,
    /// 用户自定义母号备注名称（便于区分多个同名空间，支持模糊检索）
    pub remark: String,
    pub has_totp: bool,
    pub has_pickup_url: bool,
    pub has_valid_session: bool,
    pub session_expires_at: Option<String>,
    /// pending | running | discovered | completed | partial | failed | skipped
    pub status: String,
    /// pending | login | discover | invite | accept | grant_owner | done
    pub current_step: String,
    pub workspace_count: i64,
    pub owner_children_count: i64,
    pub workspaces: Vec<MotherWorkspaceSummary>,
    pub last_error_code: Option<String>,
    pub last_error_msg: Option<String>,
    /// 单母号专属绑定代理（隐藏密码，空则沿用全局母号通道）
    pub bound_proxy_masked: Option<String>,
    pub has_bound_proxy: bool,
    /// 母号本人 Sub2API OAuth 授权状态
    pub sub2_status: String,
    pub sub2_step: String,
    pub has_sub2_json: bool,
    pub sub2_workspace_id: Option<String>,
    pub sub2_expires_at: Option<String>,
    pub sub2_updated_at: Option<String>,
    pub sub2_error: Option<String>,
    pub sub2_error_code: Option<String>,
    pub sub2_pushed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 子号池视图（含最新空间归属、备注、存活体检状态与 Sub2API OAuth 授权实时状态）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildAccountView {
    pub id: String,
    pub email: String,
    /// 用户自定义子号备注 / 标签（支持模糊搜索与分组交付）
    pub remark: String,
    pub has_totp: bool,
    pub has_pickup_url: bool,
    pub has_valid_session: bool,
    /// idle | assigned | owner | invalid
    pub pool_status: String,
    /// unknown | healthy_team | dropped_free | banned | phone_required | invalid_cred | error
    pub health_status: String,
    pub health_plan_type: Option<String>,
    pub health_checked_at: Option<String>,
    pub health_error: Option<String>,
    pub run_id: Option<String>,
    pub mother_email: Option<String>,
    pub workspace_name: Option<String>,
    pub platform_workspace_id: Option<String>,
    /// assigned | invited | accepting | joined | owner
    pub child_step: Option<String>,
    /// pending | running | succeeded | failed | replaced
    pub child_run_status: Option<String>,
    pub error_code: Option<String>,
    pub error_msg: Option<String>,
    /// none | authorizing | ready | failed
    pub sub2_status: String,
    /// idle | proxy | login | authorize | workspace | exchange | done | failed
    pub sub2_step: String,
    pub has_sub2_json: bool,
    pub sub2_workspace_id: Option<String>,
    pub sub2_expires_at: Option<String>,
    pub sub2_updated_at: Option<String>,
    pub sub2_error: Option<String>,
    /// 失败诊断归类码（proxy_network | email_otp | phone_required | invalid_credentials | account_banned | oauth_failed）
    pub sub2_error_code: Option<String>,
    pub sub2_pushed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 空间流水线下的单个子号状态（驱动子号 4 步微步骤条与 Sub2 授权实时进度）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRunChildView {
    pub id: String,
    pub run_id: String,
    pub child_id: String,
    pub email: String,
    pub has_totp: bool,
    pub has_pickup_url: bool,
    pub ordinal: i64,
    /// assigned | invited | accepting | joined | owner
    pub step: String,
    /// pending | running | succeeded | failed | replaced
    pub status: String,
    pub platform_member_id: Option<String>,
    pub role: String,
    pub active_proxy_tag: Option<String>,
    pub error_code: Option<String>,
    pub error_msg: Option<String>,
    /// none | authorizing | ready | failed
    pub sub2_status: String,
    /// idle | proxy | login | authorize | workspace | exchange | done | failed
    pub sub2_step: String,
    pub has_sub2_json: bool,
    pub sub2_workspace_id: Option<String>,
    pub sub2_expires_at: Option<String>,
    pub sub2_updated_at: Option<String>,
    pub sub2_error: Option<String>,
    pub sub2_error_code: Option<String>,
    pub sub2_pushed_at: Option<String>,
    pub updated_at: String,
}

/// 母号/空间流水线任务（驱动母号 5 步步骤条 + 展开子号列表）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRunView {
    pub id: String,
    pub mother_id: String,
    pub mother_email: String,
    pub platform_workspace_id: Option<String>,
    pub workspace_name: Option<String>,
    pub mother_role: Option<String>,
    pub seat_limit: Option<i64>,
    pub seat_used: Option<i64>,
    pub target_count: i64,
    /// cap | fill_all
    pub seat_mode: String,
    /// full | discover_only
    pub run_mode: String,
    /// 是否开启成 Owner 后顺带自动 Sub2 授权
    #[serde(default)]
    pub auto_sub2: bool,
    /// pending | login | discover | invite | accept | grant_owner | done
    pub step: String,
    /// queued | running | completed | partial | failed | skipped | paused
    pub status: String,
    pub active_proxy_tag: Option<String>,
    pub error_code: Option<String>,
    pub error_msg: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub updated_at: String,
    pub invited_count: usize,
    pub joined_count: usize,
    pub owner_count: usize,
    pub failed_count: usize,
    pub snapshot: Option<WorkspaceSnapshotCache>,
    pub children: Vec<WorkspaceRunChildView>,
}

/// 结构化执行日志记录。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionLogView {
    pub id: i64,
    pub run_id: Option<String>,
    pub mother_id: Option<String>,
    pub mother_email: Option<String>,
    pub child_id: Option<String>,
    pub child_email: Option<String>,
    /// mother | child | proxy | system
    pub scope: String,
    pub stage: String,
    /// info | warn | error
    pub level: String,
    pub proxy_tag: Option<String>,
    pub http_status: Option<i64>,
    pub duration_ms: Option<i64>,
    pub diagnostic_code: Option<String>,
    pub message: String,
    pub created_at: String,
}

/// 控制台顶部汇总统计。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardStats {
    pub total_mothers: i64,
    pub pending_mothers: i64,
    pub running_runs: i64,
    pub completed_runs: i64,
    pub attention_runs: i64,
    pub idle_children: i64,
    pub owner_children: i64,
    pub total_children: i64,
    pub sub2_ready_children: i64,
    pub sub2_expiring_children: i64,
    pub health_warn_children: i64,
    pub expiring_mothers: i64,
    pub paused: bool,
    pub proxy_mode: String,
    pub active_proxy_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardResponse {
    pub stats: DashboardStats,
    pub settings: AppSettings,
    pub runs: Vec<WorkspaceRunView>,
}

/// 批量导入账号请求与结果。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportAccountsRequest {
    pub content: String,
    /// 仅对母号导入有效：导入后是否立即加入运行队列
    #[serde(default)]
    pub auto_start: bool,
    /// 遇到已存在邮箱时是否覆盖更新密码 / 2FA / 取件 URL 与备注（默认 false 跳过重复）
    #[serde(default)]
    pub update_existing: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRowOutcome {
    pub line: usize,
    pub email: String,
    pub has_totp: bool,
    pub has_pickup_url: bool,
    /// imported | updated | duplicate | invalid
    pub status: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportAccountsResult {
    pub imported: usize,
    #[serde(default)]
    pub updated: usize,
    pub duplicate: usize,
    pub invalid: usize,
    pub without_totp: usize,
    pub with_pickup_url: usize,
    pub imported_ids: Vec<String>,
    pub rows: Vec<ImportRowOutcome>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAccountMaterialRequest {
    pub password: Option<String>,
    pub totp_secret: Option<String>,
    /// 若传 true 且 totp_secret 为空，则清除原有 2FA
    #[serde(default)]
    pub clear_totp: bool,
    pub pickup_url: Option<String>,
    /// 若传 true 且 pickup_url 为空，则清除原有取件 URL
    #[serde(default)]
    pub clear_pickup_url: bool,
    /// 母号或子号备注名称（Some("") 表示清空备注；仅改备注不会清除已缓存登录会话）
    pub remark: Option<String>,
    /// 单母号专属绑定代理地址（仅母号有效，加密存储，空串配合 clearBoundProxy 清空）
    pub bound_proxy_url: Option<String>,
    #[serde(default)]
    pub clear_bound_proxy: bool,
}

/// 点击母号「邀请」时现场粘贴/导入本次需要邀请的子号并直接发起定向邀请设所有者流水线。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectInviteChildrenRequest {
    pub content: String,
    pub run_id: Option<String>,
    pub child_concurrency: Option<i64>,
    /// 是否在子号成 Owner 后立即复用同一条 Sticky 出口 + 热会话完成 Sub2API OAuth 授权入库
    #[serde(default)]
    pub auto_sub2: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectInviteChildrenResponse {
    pub batch: BatchTaskDetailView,
    pub import_result: ImportAccountsResult,
}

/// 从已发现空间中移除指定成员的请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveWorkspaceMemberRequest {
    pub member_id: String,
    pub email: String,
}

/// 修改空间内已有成员角色（owner 所有者 / admin 管理员 / member 普通成员）的请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateWorkspaceMemberRoleRequest {
    pub member_id: String,
    pub email: String,
    /// owner | admin | member
    pub role: String,
}

/// 撤回空间中处于「暂缓席位 / 待接受邀请」状态的邀请请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevokeWorkspaceInviteRequest {
    pub email: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchIdsRequest {
    pub ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportAccountsRequest {
    #[serde(default)]
    pub ids: Vec<String>,
    pub pool_status: Option<String>,
    /// txt | emails
    #[serde(default = "default_export_format")]
    pub format: String,
    /// 仅导出已授权入库 Sub2 JSON 的子号
    #[serde(default)]
    pub sub2_only: bool,
}

fn default_export_format() -> String {
    "txt".to_string()
}

/// 实时总览时间分桶遥测节点（驱动 1h / 24h / 7d 走势图）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityBucketView {
    pub start_at: String,
    pub events: i64,
    pub errors: i64,
    pub owner_events: i64,
    pub avg_latency_ms: i64,
}

/// 单个母号在当前时间窗内的简要活跃指标与 12 点微折线序列。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MotherTelemetryBrief {
    pub events: i64,
    pub errors: i64,
    pub avg_latency_ms: i64,
    pub last_latency_ms: Option<i64>,
    pub sparkline: Vec<i64>,
}

/// 「实时总览」只读遥测汇总响应。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityTelemetryView {
    pub range: String,
    pub mother_id: Option<String>,
    pub total_events: i64,
    pub error_events: i64,
    pub owner_events: i64,
    pub avg_latency_ms: i64,
    pub buckets: Vec<ActivityBucketView>,
    pub mother_sparklines: std::collections::HashMap<String, MotherTelemetryBrief>,
}

/// 发起单号或批量子号 Codex OAuth 授权以生成/重新获取 Sub2API JSON。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizeChildrenSub2Request {
    pub child_ids: Vec<String>,
    pub run_id: Option<String>,
    pub workspace_id: Option<String>,
    /// auto（默认：已有 refresh_token 先秒级续期，失败回退完整 PKCE）| refresh_only | full
    #[serde(default = "default_sub2_auth_mode")]
    pub mode: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizeChildrenSub2Response {
    pub started_ids: Vec<String>,
    pub skipped_ids: Vec<String>,
}

/// 母号本人发起纯协议 Sub2API OAuth 授权请求。
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizeMotherSub2Request {
    pub workspace_id: Option<String>,
    #[serde(default = "default_sub2_auth_mode")]
    pub mode: String,
}

/// 批量打包导出 Sub2API JSON 请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSub2BundleRequest {
    #[serde(default)]
    pub child_ids: Vec<String>,
    pub run_id: Option<String>,
}

/// 一键直推已授权 Sub2API JSON 至用户配置的 Sub2API 站点。
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushSub2Request {
    #[serde(default)]
    pub child_ids: Vec<String>,
    pub run_id: Option<String>,
    pub mother_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PushSub2Response {
    pub pushed_count: usize,
    pub endpoint: String,
    pub message: String,
}

/// 一键测通 Sub2API 站点连通性与鉴权请求/响应（支持直接测试尚未保存的表单草稿）。
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestSub2ApiRequest {
    pub base_url: Option<String>,
    pub admin_token: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestSub2ApiResponse {
    pub ok: bool,
    pub endpoint: String,
    pub latency_ms: i64,
    pub message: String,
}

/// 单子号 Sub2API JSON 文本预览响应（供前端一键预览/复制，无需先落盘下载）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildSub2PreviewResponse {
    pub email: String,
    pub json: String,
    pub workspace_id: Option<String>,
    pub expires_at: Option<String>,
    pub updated_at: Option<String>,
}

/// 批量子号存活性 / 封号 / 掉车体检请求与响应。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckChildrenHealthRequest {
    pub child_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckChildrenHealthResponse {
    pub started_ids: Vec<String>,
    pub skipped_ids: Vec<String>,
}

/// 本地 SQLite 热备份记录摘要。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFileView {
    pub filename: String,
    pub size_bytes: u64,
    pub created_at: String,
}

/// 系统信息、数据目录、日志规模与备份快照概览。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfoView {
    pub version: String,
    pub data_dir: String,
    pub db_size_bytes: u64,
    pub log_count: i64,
    pub backups: Vec<BackupFileView>,
}

/// 带口令加密导出 `.tswbak` 完整资产包（数据库热备 + master.key）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportBackupBundleRequest {
    pub passphrase: String,
}

/// 带口令还原 `.tswbak` 加密备份包。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreBackupBundleRequest {
    pub passphrase: String,
    pub bundle_base64: String,
}

/// 手动立即清理过期执行日志请求。
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupLogsRequest {
    pub retention_days: Option<i64>,
}

/// 单子号原格式账密文本响应（用于一键复制或展示）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildMaterialLineResponse {
    pub email: String,
    pub line: String,
}

fn default_seat_mode() -> String {
    "cap".to_string()
}

/// 单个步骤历史事件（驱动 Studio 弹窗现代步骤轨迹与点击时间线浮层）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepTrailEntry {
    pub stage: String,
    pub level: String,
    pub message: String,
    pub proxy_tag: Option<String>,
    pub duration_ms: Option<i64>,
    pub created_at: String,
}

/// 创建批量 Studio 任务的请求（支持批量发现空间与批量邀请设所有者）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBatchRequest {
    /// discover | invite_owner
    pub kind: String,
    pub title: Option<String>,
    pub mother_ids: Vec<String>,
    /// cap | fill_all（仅 invite_owner 有效）
    #[serde(default = "default_seat_mode")]
    pub seat_mode: String,
    /// cap 模式下每空间目标子号上限（留空则沿用全局默认）
    pub target_seats: Option<i64>,
    /// 可选：更新母号并发数
    pub mother_concurrency: Option<i64>,
    /// 可选：更新单空间子号并发数
    pub child_concurrency: Option<i64>,
}

/// 批次汇总视图（驱动任务中心与运行记录页）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchTaskSummaryView {
    pub id: String,
    /// discover | invite_owner
    pub kind: String,
    pub title: String,
    /// running | completed | stopped
    pub status: String,
    /// cap | fill_all
    pub seat_mode: String,
    pub target_seats: i64,
    pub mother_concurrency: i64,
    pub child_concurrency: i64,
    pub total_count: usize,
    pub running_count: usize,
    pub queued_count: usize,
    pub done_count: usize,
    pub succeeded_count: usize,
    pub partial_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub available_seat_mothers: usize,
    pub full_seat_mothers: usize,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub updated_at: String,
}

/// 批次内的单个母号/空间任务项（含步骤历史轨迹）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchTaskItemView {
    pub item_id: String,
    pub ordinal: i64,
    pub mother_id: String,
    pub run: WorkspaceRunView,
    pub trail: Vec<StepTrailEntry>,
}

/// 批次完整详情视图（驱动 Studio 弹窗实时渲染）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchTaskDetailView {
    pub summary: BatchTaskSummaryView,
    pub items: Vec<BatchTaskItemView>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartPipelineRequest {
    /// all_pending | selected
    #[serde(default = "default_start_scope")]
    pub scope: String,
    /// full | discover_only
    #[serde(default = "default_run_mode")]
    pub mode: String,
    #[serde(default)]
    pub mother_ids: Vec<String>,
}

fn default_start_scope() -> String {
    "all_pending".to_string()
}

fn default_run_mode() -> String {
    "full".to_string()
}

/// SSE 实时事件载荷（通过 /api/v1/events 推送）。
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum SseEvent {
    RunUpdated { run_id: String },
    LogAppended(ExecutionLogView),
    StatsChanged,
    ProxyChanged,
}

/// 内部账号凭据（解密后仅用于发起协议请求）。
#[derive(Debug, Clone)]
pub struct AccountMaterial {
    pub id: String,
    pub email: String,
    pub password: String,
    pub totp_secret: Option<String>,
    pub pickup_url: Option<String>,
}

/// 持久化缓存的网页 Personal Session（加密存储）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredPersonalSession {
    pub access_token: String,
    pub device_id: String,
    pub cookies: Vec<StoredCookie>,
    pub expires_at: String,
    pub session_expires_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredCookie {
    pub name: String,
    pub value: String,
    pub host: String,
}

/// 标准化并校验取件 URL（自动兼容 remail.aishop6.com 迁移至 remail.best，保留完整路径与凭据参数）。
pub fn normalize_pickup_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("取件 URL 为空".to_string());
    }
    if trimmed.len() > 2048 || trimmed.chars().any(char::is_whitespace) {
        return Err("取件 URL 长度超限或包含空白字符".to_string());
    }
    let mut parsed =
        url::Url::parse(trimmed).map_err(|_| "取件 URL 格式无效，需以 http:// 或 https:// 开头".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("取件 URL 仅支持合法的 http(s):// 地址".to_string());
    }
    // 兼容 Remail 旧域名自动迁移
    if parsed
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("remail.aishop6.com"))
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && matches!(parsed.port(), None | Some(80) | Some(443))
    {
        let _ = parsed.set_scheme("https");
        let _ = parsed.set_host(Some("remail.best"));
        let _ = parsed.set_port(None);
    }
    Ok(parsed.to_string())
}

/// 统一账号文本解析器：自动识别 `----`、`---`、`|`、Tab 分隔符，
/// 完整兼容：
/// - `账号----密码`
/// - `账号----密码----2FA`
/// - `账号----密码----取件URL`（无 2FA 但带取件 URL）
/// - `账号----密码----2FA----取件URL`（4 段完整格式，2FA 可留空）
pub struct ParsedAccountLine {
    pub line: usize,
    pub email: String,
    pub password: String,
    pub totp_secret: Option<String>,
    pub pickup_url: Option<String>,
    pub remark: Option<String>,
    pub error: Option<String>,
}

pub fn parse_account_lines(content: &str) -> Vec<ParsedAccountLine> {
    let mut results = Vec::new();
    for (idx, raw_line) in content.lines().enumerate() {
        let cleaned = raw_line
            .replace('\u{feff}', "")
            .replace('\u{200b}', "")
            .replace('\u{3000}', " ");
        let trimmed = cleaned.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let line_no = idx + 1;
        // 兼容最多 5 段（第 5 段为可选备注/标签：`邮箱----密码----2FA----取件URL----备注`）
        let parts: Vec<&str> = if trimmed.contains("----") {
            trimmed.splitn(5, "----").map(str::trim).collect()
        } else if trimmed.contains("---") {
            trimmed.splitn(5, "---").map(str::trim).collect()
        } else if trimmed.contains('\t') {
            trimmed.splitn(5, '\t').map(str::trim).collect()
        } else if trimmed.contains('|') {
            trimmed.splitn(5, '|').map(str::trim).collect()
        } else {
            vec![trimmed]
        };

        if parts.len() < 2 {
            results.push(ParsedAccountLine {
                line: line_no,
                email: parts.first().copied().unwrap_or("—").to_string(),
                password: String::new(),
                totp_secret: None,
                pickup_url: None,
                remark: None,
                error: Some(
                    "格式无效，应为 账号----密码----2FA 或 账号----密码----2FA----取件URL(----备注)"
                        .to_string(),
                ),
            });
            continue;
        }

        let email = parts[0].to_ascii_lowercase();
        let password = parts[1].to_string();
        if !is_valid_email(&email) {
            results.push(ParsedAccountLine {
                line: line_no,
                email,
                password: String::new(),
                totp_secret: None,
                pickup_url: None,
                remark: None,
                error: Some("邮箱格式无效".to_string()),
            });
            continue;
        }
        if password.is_empty() || password.len() > 1024 {
            results.push(ParsedAccountLine {
                line: line_no,
                email,
                password: String::new(),
                totp_secret: None,
                pickup_url: None,
                remark: None,
                error: Some("密码为空或过长".to_string()),
            });
            continue;
        }

        let raw_third = parts.get(2).copied().unwrap_or("").trim();
        let raw_fourth = parts.get(3).copied().unwrap_or("").trim();
        let raw_fifth = parts.get(4).copied().unwrap_or("").trim();

        // 智能识别：若只有 3 段且第 3 段以 http(s):// 开头，自动归类为无 2FA + 取件 URL
        let (raw_totp, raw_pickup) = if raw_fourth.is_empty()
            && (raw_third.starts_with("http://") || raw_third.starts_with("https://"))
        {
            ("", raw_third)
        } else {
            (raw_third, raw_fourth)
        };

        let totp_secret = if raw_totp.is_empty() {
            None
        } else {
            match crate::crypto::normalize_totp_secret(raw_totp) {
                Some(norm) => Some(norm),
                None => {
                    results.push(ParsedAccountLine {
                        line: line_no,
                        email,
                        password: String::new(),
                        totp_secret: None,
                        pickup_url: None,
                        remark: None,
                        error: Some("2FA 密钥不是合法 Base32 格式".to_string()),
                    });
                    continue;
                }
            }
        };

        let pickup_url = if raw_pickup.is_empty() {
            None
        } else {
            match normalize_pickup_url(raw_pickup) {
                Ok(norm) => Some(norm),
                Err(msg) => {
                    results.push(ParsedAccountLine {
                        line: line_no,
                        email,
                        password: String::new(),
                        totp_secret: None,
                        pickup_url: None,
                        remark: None,
                        error: Some(msg),
                    });
                    continue;
                }
            }
        };

        let remark = if raw_fifth.is_empty() {
            None
        } else {
            Some(raw_fifth.chars().take(120).collect())
        };

        results.push(ParsedAccountLine {
            line: line_no,
            email,
            password,
            totp_secret,
            pickup_url,
            remark,
            error: None,
        });
    }
    results
}

fn is_valid_email(value: &str) -> bool {
    if value.is_empty() || value.len() > 254 || value.contains(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_four_part_with_remail_pickup_url() {
        let sample = concat!(
            "child123456@example.com----DemoPass123!@----JBSWY3DPEHPK3PXP----",
            "https://remail.best/pickup?email=child123456%40example.com&token=st_00000000-0000-0000-0000-000000000000\n",
            "plain@example.com----Secret123----https://remail.aishop6.com/pickup?email=plain%40example.com&token=st_123\n",
            "legacy@example.com----Pass123----JBSWY3DPEHPK3PXP\n",
            "no2fa@example.com----Pass456--------https://remail.best/pickup?email=no2fa%40example.com&token=st_456\n"
        );
        let parsed = parse_account_lines(sample);
        assert_eq!(parsed.len(), 4);
        assert!(parsed[0].error.is_none());
        assert_eq!(parsed[0].email, "child123456@example.com");
        assert_eq!(parsed[0].password, "DemoPass123!@");
        assert_eq!(
            parsed[0].totp_secret.as_deref(),
            Some("JBSWY3DPEHPK3PXP")
        );
        assert!(
            parsed[0]
                .pickup_url
                .as_deref()
                .unwrap()
                .starts_with("https://remail.best/pickup?email=")
        );

        assert!(parsed[1].error.is_none());
        assert!(parsed[1].totp_secret.is_none());
        assert!(
            parsed[1]
                .pickup_url
                .as_deref()
                .unwrap()
                .starts_with("https://remail.best/pickup?")
        );

        assert!(parsed[2].error.is_none());
        assert!(parsed[2].pickup_url.is_none());

        assert!(parsed[3].error.is_none());
        assert!(parsed[3].totp_secret.is_none());
        assert!(parsed[3].pickup_url.is_some());
    }
}
