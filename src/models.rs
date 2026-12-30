use serde::{Deserialize, Serialize};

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
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            default_seats_per_workspace: 4,
            mother_concurrency: 3,
            child_concurrency: 4,
            proxy_max_retries: 3,
            remote_auth_enabled: false,
            remote_password_set: false,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettingsRequest {
    pub default_seats_per_workspace: i64,
    pub mother_concurrency: i64,
    pub child_concurrency: i64,
    pub proxy_max_retries: i64,
    pub remote_auth_enabled: Option<bool>,
    pub remote_password: Option<String>,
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
    pub pending_invites_count: Option<i64>,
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
    pub created_at: String,
    pub updated_at: String,
}

/// 子号池视图（含最新空间归属与 Sub2API OAuth 授权实时状态）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildAccountView {
    pub id: String,
    pub email: String,
    pub has_totp: bool,
    pub has_pickup_url: bool,
    pub has_valid_session: bool,
    /// idle | assigned | owner | invalid
    pub pool_status: String,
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
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRowOutcome {
    pub line: usize,
    pub email: String,
    pub has_totp: bool,
    pub has_pickup_url: bool,
    /// imported | duplicate | invalid
    pub status: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportAccountsResult {
    pub imported: usize,
    pub duplicate: usize,
    pub invalid: usize,
    pub without_totp: usize,
    pub with_pickup_url: usize,
    pub imported_ids: Vec<String>,
    pub rows: Vec<ImportRowOutcome>,
}

#[derive(Debug, Deserialize)]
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
    /// 母号备注名称（Some("") 表示清空备注；仅改备注不会清除已缓存登录会话）
    pub remark: Option<String>,
}

/// 点击母号「邀请」时现场粘贴/导入本次需要邀请的子号并直接发起定向邀请设所有者流水线。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectInviteChildrenRequest {
    pub content: String,
    pub run_id: Option<String>,
    pub child_concurrency: Option<i64>,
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
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizeChildrenSub2Response {
    pub started_ids: Vec<String>,
    pub skipped_ids: Vec<String>,
}

/// 批量打包导出 Sub2API JSON 请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSub2BundleRequest {
    #[serde(default)]
    pub child_ids: Vec<String>,
    pub run_id: Option<String>,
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
        // 优先用 4 段上限切分，防止取件 URL 内部参数意外包含分隔符被截断
        let parts: Vec<&str> = if trimmed.contains("----") {
            trimmed.splitn(4, "----").map(str::trim).collect()
        } else if trimmed.contains("---") {
            trimmed.splitn(4, "---").map(str::trim).collect()
        } else if trimmed.contains('\t') {
            trimmed.splitn(4, '\t').map(str::trim).collect()
        } else if trimmed.contains('|') {
            trimmed.splitn(4, '|').map(str::trim).collect()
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
                error: Some(
                    "格式无效，应为 账号----密码----2FA 或 账号----密码----2FA----取件URL"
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
                error: Some("密码为空或过长".to_string()),
            });
            continue;
        }

        let raw_third = parts.get(2).copied().unwrap_or("").trim();
        let raw_fourth = parts.get(3).copied().unwrap_or("").trim();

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
                        error: Some(msg),
                    });
                    continue;
                }
            }
        };

        results.push(ParsedAccountLine {
            line: line_no,
            email,
            password,
            totp_secret,
            pickup_url,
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
