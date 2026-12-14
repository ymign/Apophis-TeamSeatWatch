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

/// 代理模式配置（不包含明文密码返回给前端）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfigView {
    /// direct | cliproxy | b2proxy | proxy1024 | custom_template | static_list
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
    /// 自定义动态模板（例如 socks5h://user-sid-{session}-t-{minutes}:pass@host:port），回传时隐藏密码段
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

/// 空间内单个成员或待接受邀请的持久化摘要（供已发现空间免同步直接查看）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceMemberSummary {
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
    pub pending_invites_count: Option<i64>,
    pub subscription_active: Option<bool>,
    pub synced_at: Option<String>,
    pub owner_count: i64,
    pub target_count: i64,
    pub invited_count: i64,
    pub failed_count: i64,
    pub status: String,
    pub error_code: Option<String>,
    pub error_msg: Option<String>,
}

/// 母号池视图（不暴露密码与 2FA 明文）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MotherAccountView {
    pub id: String,
    pub email: String,
    pub has_totp: bool,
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

/// 子号池视图。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildAccountView {
    pub id: String,
    pub email: String,
    pub has_totp: bool,
    pub has_valid_session: bool,
    /// idle | assigned | owner | invalid
    pub pool_status: String,
    pub run_id: Option<String>,
    pub mother_email: Option<String>,
    pub workspace_name: Option<String>,
    /// assigned | invited | accepting | joined | owner
    pub child_step: Option<String>,
    /// pending | running | succeeded | failed | replaced
    pub child_run_status: Option<String>,
    pub error_code: Option<String>,
    pub error_msg: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 空间流水线下的单个子号状态（驱动子号 4 步微步骤条）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRunChildView {
    pub id: String,
    pub run_id: String,
    pub child_id: String,
    pub email: String,
    pub has_totp: bool,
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

/// 统一账号文本解析器：自动识别 `----`、`---`、`|`、Tab 分隔符，
/// 兼容「邮箱+密码+2FA」与「邮箱+密码（无 2FA）」两种格式。
pub struct ParsedAccountLine {
    pub line: usize,
    pub email: String,
    pub password: String,
    pub totp_secret: Option<String>,
    pub error: Option<String>,
}

pub fn parse_account_lines(content: &str) -> Vec<ParsedAccountLine> {
    let mut results = Vec::new();
    for (idx, raw_line) in content.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let line_no = idx + 1;
        let parts: Vec<&str> = if trimmed.contains("----") {
            trimmed.split("----").map(str::trim).collect()
        } else if trimmed.contains("---") {
            trimmed.split("---").map(str::trim).collect()
        } else if trimmed.contains('\t') {
            trimmed.split('\t').map(str::trim).collect()
        } else if trimmed.contains('|') {
            trimmed.split('|').map(str::trim).collect()
        } else {
            vec![trimmed]
        };

        if parts.len() < 2 || parts.len() > 4 {
            results.push(ParsedAccountLine {
                line: line_no,
                email: parts.first().copied().unwrap_or("—").to_string(),
                password: String::new(),
                totp_secret: None,
                error: Some("格式无效，应为 邮箱----密码 或 邮箱----密码----2FA".to_string()),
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
                error: Some("密码为空或过长".to_string()),
            });
            continue;
        }

        let raw_totp = parts.get(2).copied().unwrap_or("").trim();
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
                        error: Some("2FA 密钥不是合法 Base32 格式".to_string()),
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
