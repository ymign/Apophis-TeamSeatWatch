use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use sqlx::{
    Row, SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::crypto::{Vault, hash_remote_password, normalize_totp_secret};
use crate::error::{AppError, AppResult};
use crate::models::*;

/// 新版极简 7 表 SQLite Schema（取代旧版 62 个 PostgreSQL 迁移文件）。
const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS app_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    default_seats_per_workspace INTEGER NOT NULL DEFAULT 4,
    mother_concurrency INTEGER NOT NULL DEFAULT 3,
    child_concurrency INTEGER NOT NULL DEFAULT 4,
    proxy_max_retries INTEGER NOT NULL DEFAULT 3,
    remote_auth_enabled INTEGER NOT NULL DEFAULT 0,
    remote_password_hash TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS proxy_config (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    mode TEXT NOT NULL DEFAULT 'direct',
    config_json TEXT NOT NULL,
    secret_enc TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS mother_accounts (
    id TEXT PRIMARY KEY,
    email TEXT NOT NULL UNIQUE,
    password_enc TEXT NOT NULL,
    totp_enc TEXT,
    has_totp INTEGER NOT NULL DEFAULT 0,
    pickup_url_enc TEXT,
    has_pickup_url INTEGER NOT NULL DEFAULT 0,
    session_enc TEXT,
    session_expires_at TEXT,
    status TEXT NOT NULL DEFAULT 'pending',
    current_step TEXT NOT NULL DEFAULT 'pending',
    last_error_code TEXT,
    last_error_msg TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS child_accounts (
    id TEXT PRIMARY KEY,
    email TEXT NOT NULL UNIQUE,
    password_enc TEXT NOT NULL,
    totp_enc TEXT,
    has_totp INTEGER NOT NULL DEFAULT 0,
    pickup_url_enc TEXT,
    has_pickup_url INTEGER NOT NULL DEFAULT 0,
    session_enc TEXT,
    session_expires_at TEXT,
    pool_status TEXT NOT NULL DEFAULT 'idle',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS workspace_runs (
    id TEXT PRIMARY KEY,
    mother_id TEXT NOT NULL REFERENCES mother_accounts(id) ON DELETE CASCADE,
    platform_workspace_id TEXT,
    workspace_name TEXT,
    mother_role TEXT,
    seat_limit INTEGER,
    seat_used INTEGER,
    snapshot_json TEXT,
    target_count INTEGER NOT NULL DEFAULT 4,
    seat_mode TEXT NOT NULL DEFAULT 'cap',
    run_mode TEXT NOT NULL DEFAULT 'full',
    step TEXT NOT NULL DEFAULT 'pending',
    status TEXT NOT NULL DEFAULT 'queued',
    active_proxy_tag TEXT,
    error_code TEXT,
    error_msg TEXT,
    started_at TEXT,
    finished_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS batch_tasks (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'running',
    seat_mode TEXT NOT NULL DEFAULT 'cap',
    target_seats INTEGER NOT NULL DEFAULT 4,
    mother_concurrency INTEGER NOT NULL DEFAULT 3,
    child_concurrency INTEGER NOT NULL DEFAULT 4,
    total_count INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    finished_at TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS batch_task_items (
    id TEXT PRIMARY KEY,
    batch_id TEXT NOT NULL REFERENCES batch_tasks(id) ON DELETE CASCADE,
    mother_id TEXT NOT NULL REFERENCES mother_accounts(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL REFERENCES workspace_runs(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE(batch_id, run_id)
);

CREATE TABLE IF NOT EXISTS workspace_run_children (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES workspace_runs(id) ON DELETE CASCADE,
    child_id TEXT NOT NULL REFERENCES child_accounts(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL,
    step TEXT NOT NULL DEFAULT 'assigned',
    status TEXT NOT NULL DEFAULT 'pending',
    platform_member_id TEXT,
    role TEXT NOT NULL DEFAULT 'unknown',
    active_proxy_tag TEXT,
    error_code TEXT,
    error_msg TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(run_id, child_id)
);

CREATE TABLE IF NOT EXISTS execution_logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT REFERENCES workspace_runs(id) ON DELETE CASCADE,
    mother_id TEXT REFERENCES mother_accounts(id) ON DELETE CASCADE,
    child_id TEXT REFERENCES child_accounts(id) ON DELETE CASCADE,
    scope TEXT NOT NULL,
    stage TEXT NOT NULL,
    level TEXT NOT NULL DEFAULT 'info',
    proxy_tag TEXT,
    http_status INTEGER,
    duration_ms INTEGER,
    diagnostic_code TEXT,
    message TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_runs_mother ON workspace_runs(mother_id);
CREATE INDEX IF NOT EXISTS idx_runs_status ON workspace_runs(status, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_run_children_run ON workspace_run_children(run_id, ordinal);
CREATE INDEX IF NOT EXISTS idx_run_children_child ON workspace_run_children(child_id);
CREATE INDEX IF NOT EXISTS idx_children_pool ON child_accounts(pool_status, created_at);
CREATE INDEX IF NOT EXISTS idx_logs_run ON execution_logs(run_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_logs_mother ON execution_logs(mother_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_logs_child ON execution_logs(child_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_batches_created ON batch_tasks(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_batch_items_batch ON batch_task_items(batch_id, ordinal);
CREATE INDEX IF NOT EXISTS idx_batch_items_run ON batch_task_items(run_id);
"#;

pub fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

/// 数据库访问层封装（内嵌 SQLite WAL + 加密存储 + 串行化分配锁防多母号抢号竞态）。
#[derive(Clone)]
pub struct Database {
    pub pool: SqlitePool,
    pub vault: Vault,
    /// 串行化子号池分配/替换/入队事务，彻底消除 SQLite DEFERRED 升级写锁死锁与跨母号抢同一子号竞态。
    alloc_lock: Arc<Mutex<()>>,
}

impl Database {
    pub async fn connect(db_path: &Path, vault: Vault) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建数据库目录失败 ({}): {e}", parent.display()))?;
        }

        let url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
        let opts = SqliteConnectOptions::from_str(&url)
            .map_err(|e| format!("SQLite 连接串无效: {e}"))?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(std::time::Duration::from_secs(10));

        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await
            .map_err(|e| format!("连接 SQLite 失败: {e}"))?;

        let db = Self {
            pool,
            vault,
            alloc_lock: Arc::new(Mutex::new(())),
        };
        db.init_schema().await?;
        db.recover_interrupted_runs().await?;
        Ok(db)
    }

    #[cfg(test)]
    pub async fn connect_memory(vault: Vault) -> Self {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .unwrap();
        let db = Self {
            pool,
            vault,
            alloc_lock: Arc::new(Mutex::new(())),
        };
        db.init_schema().await.unwrap();
        db
    }

    async fn init_schema(&self) -> Result<(), String> {
        // 逐条执行建表与索引语句
        for stmt in SCHEMA_SQL.split(';') {
            let trimmed = stmt.trim();
            if trimmed.is_empty() {
                continue;
            }
            sqlx::query(trimmed)
                .execute(&self.pool)
                .await
                .map_err(|e| format!("初始化 SQLite Schema 失败: {e}"))?;
        }

        let now = now_iso();
        sqlx::query(
            "INSERT OR IGNORE INTO app_settings (id, updated_at) VALUES (1, ?)",
        )
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| format!("初始化默认设置失败: {e}"))?;

        let default_proxy_json =
            serde_json::to_string(&ProxyPublicConfig::default()).unwrap_or_else(|_| "{}".into());
        sqlx::query(
            "INSERT OR IGNORE INTO proxy_config (id, mode, config_json, updated_at) VALUES (1, 'direct', ?, ?)",
        )
        .bind(&default_proxy_json)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| format!("初始化默认代理配置失败: {e}"))?;

        // 兼容老版本数据库：幂等补齐 workspace_runs.seat_mode 列
        let run_cols = sqlx::query("PRAGMA table_info(workspace_runs)")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| format!("检查 workspace_runs 表结构失败: {e}"))?;
        let has_seat_mode = run_cols
            .iter()
            .any(|r| r.get::<String, _>("name") == "seat_mode");
        if !has_seat_mode {
            sqlx::query("ALTER TABLE workspace_runs ADD COLUMN seat_mode TEXT NOT NULL DEFAULT 'cap'")
                .execute(&self.pool)
                .await
                .map_err(|e| format!("迁移 seat_mode 列失败: {e}"))?;
        }
        let has_snapshot_json = run_cols
            .iter()
            .any(|r| r.get::<String, _>("name") == "snapshot_json");
        if !has_snapshot_json {
            sqlx::query("ALTER TABLE workspace_runs ADD COLUMN snapshot_json TEXT")
                .execute(&self.pool)
                .await
                .map_err(|e| format!("迁移 snapshot_json 列失败: {e}"))?;
        }
        let has_ws_access = run_cols
            .iter()
            .any(|r| r.get::<String, _>("name") == "workspace_access_enc");
        if !has_ws_access {
            sqlx::query("ALTER TABLE workspace_runs ADD COLUMN workspace_access_enc TEXT")
                .execute(&self.pool)
                .await
                .map_err(|e| format!("迁移 workspace_access_enc 列失败: {e}"))?;
        }
        let has_auto_sub2 = run_cols
            .iter()
            .any(|r| r.get::<String, _>("name") == "auto_sub2");
        if !has_auto_sub2 {
            sqlx::query(
                "ALTER TABLE workspace_runs ADD COLUMN auto_sub2 INTEGER NOT NULL DEFAULT 0",
            )
            .execute(&self.pool)
            .await
            .map_err(|e| format!("迁移 workspace_runs.auto_sub2 列失败: {e}"))?;
        }

        // 幂等补齐 app_settings 扩展配置列（Sub2 导出模板、直推配置、自动化与日志保留天数）
        let setting_cols = sqlx::query("PRAGMA table_info(app_settings)")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| format!("检查 app_settings 表结构失败: {e}"))?;
        for (col_name, col_def) in [
            ("extra_json", "TEXT"),
            ("sub2_api_token_enc", "TEXT"),
        ] {
            if !setting_cols
                .iter()
                .any(|r| r.get::<String, _>("name") == col_name)
            {
                sqlx::query(&format!(
                    "ALTER TABLE app_settings ADD COLUMN {col_name} {col_def}"
                ))
                .execute(&self.pool)
                .await
                .map_err(|e| format!("迁移 app_settings.{col_name} 列失败: {e}"))?;
            }
        }

        // 兼容老版本数据库：幂等补齐 mother_accounts / child_accounts 的取件 URL、备注、Sub2 与体检列
        for table in ["mother_accounts", "child_accounts"] {
            let cols = sqlx::query(&format!("PRAGMA table_info({table})"))
                .fetch_all(&self.pool)
                .await
                .map_err(|e| format!("检查 {table} 表结构失败: {e}"))?;
            if !cols.iter().any(|r| r.get::<String, _>("name") == "pickup_url_enc") {
                sqlx::query(&format!("ALTER TABLE {table} ADD COLUMN pickup_url_enc TEXT"))
                    .execute(&self.pool)
                    .await
                    .map_err(|e| format!("迁移 {table}.pickup_url_enc 列失败: {e}"))?;
            }
            if !cols.iter().any(|r| r.get::<String, _>("name") == "has_pickup_url") {
                sqlx::query(&format!(
                    "ALTER TABLE {table} ADD COLUMN has_pickup_url INTEGER NOT NULL DEFAULT 0"
                ))
                .execute(&self.pool)
                .await
                .map_err(|e| format!("迁移 {table}.has_pickup_url 列失败: {e}"))?;
            }
            if table == "mother_accounts" {
                let mother_migrations = [
                    ("remark", "TEXT NOT NULL DEFAULT ''"),
                    ("bound_proxy_enc", "TEXT"),
                    ("bound_proxy_masked", "TEXT"),
                    ("sub2_json_enc", "TEXT"),
                    ("sub2_status", "TEXT NOT NULL DEFAULT 'none'"),
                    ("sub2_step", "TEXT NOT NULL DEFAULT 'idle'"),
                    ("sub2_workspace_id", "TEXT"),
                    ("sub2_expires_at", "TEXT"),
                    ("sub2_updated_at", "TEXT"),
                    ("sub2_error", "TEXT"),
                    ("sub2_error_code", "TEXT"),
                    ("sub2_pushed_at", "TEXT"),
                ];
                for (col_name, col_def) in mother_migrations {
                    if !cols.iter().any(|r| r.get::<String, _>("name") == col_name) {
                        sqlx::query(&format!(
                            "ALTER TABLE mother_accounts ADD COLUMN {col_name} {col_def}"
                        ))
                        .execute(&self.pool)
                        .await
                        .map_err(|e| format!("迁移 mother_accounts.{col_name} 列失败: {e}"))?;
                    }
                }
            }
            if table == "child_accounts" {
                let sub2_migrations = [
                    ("remark", "TEXT NOT NULL DEFAULT ''"),
                    ("health_status", "TEXT NOT NULL DEFAULT 'unknown'"),
                    ("health_plan_type", "TEXT"),
                    ("health_checked_at", "TEXT"),
                    ("health_error", "TEXT"),
                    ("sub2_json_enc", "TEXT"),
                    ("sub2_status", "TEXT NOT NULL DEFAULT 'none'"),
                    ("sub2_step", "TEXT NOT NULL DEFAULT 'idle'"),
                    ("sub2_workspace_id", "TEXT"),
                    ("sub2_expires_at", "TEXT"),
                    ("sub2_updated_at", "TEXT"),
                    ("sub2_error", "TEXT"),
                    ("sub2_error_code", "TEXT"),
                    ("sub2_pushed_at", "TEXT"),
                ];
                for (col_name, col_def) in sub2_migrations {
                    if !cols.iter().any(|r| r.get::<String, _>("name") == col_name) {
                        sqlx::query(&format!(
                            "ALTER TABLE child_accounts ADD COLUMN {col_name} {col_def}"
                        ))
                        .execute(&self.pool)
                        .await
                        .map_err(|e| format!("迁移 child_accounts.{col_name} 列失败: {e}"))?;
                    }
                }
            }
        }

        Ok(())
    }

    /// 启动时自动清理上次异常退出的 running / authorizing 状态，便于用户一键续跑或重新授权。
    async fn recover_interrupted_runs(&self) -> Result<(), String> {
        let now = now_iso();
        sqlx::query(
            r#"
            UPDATE child_accounts
            SET sub2_status = CASE WHEN sub2_json_enc IS NOT NULL AND sub2_json_enc != '' THEN 'ready' ELSE 'none' END,
                sub2_step = CASE WHEN sub2_json_enc IS NOT NULL AND sub2_json_enc != '' THEN 'done' ELSE 'idle' END,
                updated_at = ?
            WHERE sub2_status = 'authorizing'
            "#,
        )
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| format!("恢复中断子号 Sub2 授权状态失败: {e}"))?;
        sqlx::query(
            r#"
            UPDATE mother_accounts
            SET sub2_status = CASE WHEN sub2_json_enc IS NOT NULL AND sub2_json_enc != '' THEN 'ready' ELSE 'none' END,
                sub2_step = CASE WHEN sub2_json_enc IS NOT NULL AND sub2_json_enc != '' THEN 'done' ELSE 'idle' END,
                updated_at = ?
            WHERE sub2_status = 'authorizing'
            "#,
        )
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| format!("恢复中断母号 Sub2 授权状态失败: {e}"))?;
        sqlx::query(
            "UPDATE workspace_runs SET status = 'paused', active_proxy_tag = NULL, updated_at = ? WHERE status = 'running'",
        )
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| format!("恢复中断任务失败: {e}"))?;

        sqlx::query(
            "UPDATE workspace_run_children SET status = 'pending', active_proxy_tag = NULL, updated_at = ? WHERE status = 'running'",
        )
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| format!("恢复中断子号状态失败: {e}"))?;

        sqlx::query(
            "UPDATE mother_accounts SET status = 'pending', updated_at = ? WHERE status = 'running'",
        )
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| format!("恢复母号状态失败: {e}"))?;

        // 上次意外中断时停留在 running 的批次安全置为 stopped，保留已跑进度供用户一键续跑
        sqlx::query(
            "UPDATE batch_tasks SET status = 'stopped', finished_at = COALESCE(finished_at, ?), updated_at = ? WHERE status = 'running'",
        )
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| format!("恢复中断批次状态失败: {e}"))?;

        Ok(())
    }

    // ==================== Settings ====================

    pub async fn get_settings(&self) -> AppResult<AppSettings> {
        let row = sqlx::query(
            "SELECT default_seats_per_workspace, mother_concurrency, child_concurrency, proxy_max_retries, remote_auth_enabled, remote_password_hash, extra_json, sub2_api_token_enc FROM app_settings WHERE id = 1",
        )
        .fetch_one(&self.pool)
        .await?;

        let hash: Option<String> = row.get("remote_password_hash");
        let extra: AppSettingsExtra = row
            .get::<Option<String>, _>("extra_json")
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let sub2_token_enc: Option<String> = row.get("sub2_api_token_enc");
        Ok(AppSettings {
            default_seats_per_workspace: row.get("default_seats_per_workspace"),
            mother_concurrency: row.get("mother_concurrency"),
            child_concurrency: row.get("child_concurrency"),
            proxy_max_retries: row.get("proxy_max_retries"),
            remote_auth_enabled: row.get::<i64, _>("remote_auth_enabled") != 0,
            remote_password_set: hash.as_deref().is_some_and(|v| !v.is_empty()),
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
            sub2_api_token_set: sub2_token_enc.as_deref().is_some_and(|v| !v.is_empty()),
        })
    }

    /// 读取已加密保存的 Sub2API 管理员 Token 明文（仅后端直推请求使用）。
    pub async fn get_sub2_api_token(&self) -> AppResult<Option<String>> {
        let enc: Option<String> = sqlx::query_scalar(
            "SELECT sub2_api_token_enc FROM app_settings WHERE id = 1",
        )
        .fetch_optional(&self.pool)
        .await?
        .flatten();
        open_optional_vault(&self.vault, enc)
    }

    pub async fn get_remote_password_hash(&self) -> AppResult<Option<String>> {
        let row = sqlx::query(
            "SELECT remote_auth_enabled, remote_password_hash FROM app_settings WHERE id = 1",
        )
        .fetch_one(&self.pool)
        .await?;
        let enabled: i64 = row.get("remote_auth_enabled");
        if enabled == 0 {
            return Ok(None);
        }
        Ok(row.get("remote_password_hash"))
    }

    pub async fn update_settings(&self, req: UpdateSettingsRequest) -> AppResult<AppSettings> {
        if !(1..=20).contains(&req.default_seats_per_workspace) {
            return Err(AppError::bad_request(
                "invalid_seats",
                "每空间默认子号数需在 1 ~ 20 之间",
            ));
        }
        if !(1..=20).contains(&req.mother_concurrency) {
            return Err(AppError::bad_request(
                "invalid_mother_concurrency",
                "母号并发数需在 1 ~ 20 之间",
            ));
        }
        if !(1..=10).contains(&req.child_concurrency) {
            return Err(AppError::bad_request(
                "invalid_child_concurrency",
                "单空间子号并发数需在 1 ~ 10 之间",
            ));
        }
        if !(0..=10).contains(&req.proxy_max_retries) {
            return Err(AppError::bad_request(
                "invalid_proxy_retries",
                "代理自动换线重试次数需在 0 ~ 10 之间",
            ));
        }

        let current_row = sqlx::query(
            "SELECT remote_auth_enabled, remote_password_hash, extra_json, sub2_api_token_enc FROM app_settings WHERE id = 1",
        )
        .fetch_one(&self.pool)
        .await?;
        let current_enabled = current_row.get::<i64, _>("remote_auth_enabled") != 0;
        let current_hash: Option<String> = current_row.get("remote_password_hash");
        let mut extra: AppSettingsExtra = current_row
            .get::<Option<String>, _>("extra_json")
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let current_sub2_token_enc: Option<String> = current_row.get("sub2_api_token_enc");

        let new_hash = match req.remote_password.as_deref().map(str::trim) {
            Some(pw) if !pw.is_empty() => {
                if pw.len() < 6 {
                    return Err(AppError::bad_request(
                        "weak_password",
                        "远程访问密码至少需要 6 位字符",
                    ));
                }
                Some(hash_remote_password(pw).map_err(AppError::internal)?)
            }
            _ => current_hash,
        };

        // 若未显式传入 remote_auth_enabled，保持当前开关状态不被误关
        let enabled = req.remote_auth_enabled.unwrap_or(current_enabled);
        if enabled && new_hash.is_none() {
            return Err(AppError::bad_request(
                "password_required",
                "开启远程访问密码前请先设置密码",
            ));
        }

        if let Some(v) = req.auto_sub2_after_owner {
            extra.auto_sub2_after_owner = v;
        }
        if let Some(v) = req.auto_refresh_sub2_enabled {
            extra.auto_refresh_sub2_enabled = v;
        }
        if let Some(days) = req.log_retention_days {
            extra.log_retention_days = days.clamp(0, 365);
        }
        if let Some(v) = req.auto_backup_enabled {
            extra.auto_backup_enabled = v;
        }
        if let Some(ref prefix) = req.sub2_export_name_prefix {
            let trimmed: String = prefix.trim().chars().take(48).collect();
            extra.sub2_export_name_prefix = trimmed;
        }
        if let Some(v) = req.sub2_export_concurrency {
            extra.sub2_export_concurrency = v.clamp(1, 500);
        }
        if let Some(v) = req.sub2_export_priority {
            extra.sub2_export_priority = v.clamp(0, 100);
        }
        if let Some(v) = req.sub2_export_rate_multiplier {
            if v.is_finite() && v > 0.0 && v <= 100.0 {
                extra.sub2_export_rate_multiplier = v;
            }
        }
        if let Some(ref mode) = req.sub2_export_privacy_mode {
            let m = mode.trim();
            if matches!(m, "training_off" | "default" | "training_on") {
                extra.sub2_export_privacy_mode = m.to_string();
            }
        }
        if let Some(ref proxy_url) = req.sub2_export_proxy_url {
            extra.sub2_export_proxy_url = proxy_url.trim().to_string();
        }
        if let Some(ref group_ids) = req.sub2_export_group_ids {
            extra.sub2_export_group_ids = group_ids.trim().chars().take(120).collect();
        }
        if let Some(ref base_url) = req.sub2_api_base_url {
            let trimmed = base_url.trim().trim_end_matches('/').to_string();
            if !trimmed.is_empty()
                && !trimmed.starts_with("http://")
                && !trimmed.starts_with("https://")
            {
                return Err(AppError::bad_request(
                    "invalid_sub2_api_url",
                    "Sub2API 站点地址需以 http:// 或 https:// 开头",
                ));
            }
            extra.sub2_api_base_url = trimmed;
        }

        let new_sub2_token_enc = if req.clear_sub2_api_token {
            None
        } else if let Some(tok) = req.sub2_api_token.as_deref().map(str::trim) {
            if !tok.is_empty() {
                Some(self.vault.seal(tok).map_err(AppError::internal)?)
            } else {
                current_sub2_token_enc
            }
        } else {
            current_sub2_token_enc
        };

        let extra_json =
            serde_json::to_string(&extra).map_err(|e| AppError::internal(e.to_string()))?;

        sqlx::query(
            "UPDATE app_settings SET default_seats_per_workspace = ?, mother_concurrency = ?, child_concurrency = ?, proxy_max_retries = ?, remote_auth_enabled = ?, remote_password_hash = ?, extra_json = ?, sub2_api_token_enc = ?, updated_at = ? WHERE id = 1",
        )
        .bind(req.default_seats_per_workspace)
        .bind(req.mother_concurrency)
        .bind(req.child_concurrency)
        .bind(req.proxy_max_retries)
        .bind(if enabled { 1 } else { 0 })
        .bind(&new_hash)
        .bind(&extra_json)
        .bind(&new_sub2_token_enc)
        .bind(now_iso())
        .execute(&self.pool)
        .await?;

        self.get_settings().await
    }

    // ==================== Proxy Config ====================

    pub async fn load_proxy_config(
        &self,
    ) -> AppResult<(ProxyPublicConfig, ProxySecretPayload, String)> {
        let row = sqlx::query(
            "SELECT mode, config_json, secret_enc, updated_at FROM proxy_config WHERE id = 1",
        )
        .fetch_one(&self.pool)
        .await?;

        let json_str: String = row.get("config_json");
        let mut public: ProxyPublicConfig =
            serde_json::from_str(&json_str).unwrap_or_else(|_| ProxyPublicConfig::default());
        public.mode = row.get("mode");

        let secret_enc: Option<String> = row.get("secret_enc");
        let secret = match secret_enc {
            Some(ref enc) if !enc.is_empty() => {
                let plain = self.vault.open(enc).map_err(AppError::internal)?;
                serde_json::from_str(&plain).unwrap_or_default()
            }
            _ => ProxySecretPayload::default(),
        };

        Ok((public, secret, row.get("updated_at")))
    }

    pub async fn get_proxy_config_view(&self) -> AppResult<ProxyConfigView> {
        let (public, secret, updated_at) = self.load_proxy_config().await?;
        Ok(ProxyConfigView {
            mother_mode: public.mother_mode,
            mother_local_proxy: public.mother_local_proxy,
            mother_fallback_proxies: public.mother_fallback_proxies,
            mode: public.mode,
            label: public.label,
            host: public.host,
            port: public.port,
            protocol: public.protocol,
            country: public.country,
            state: public.state,
            city: public.city,
            session_minutes: public.session_minutes,
            username: secret.username,
            password_set: !secret.password.is_empty(),
            template_masked: mask_proxy_template(&secret.template_url),
            template_set: !secret.template_url.trim().is_empty(),
            static_count: secret.static_proxies.len(),
            updated_at,
        })
    }

    pub async fn save_proxy_config(
        &self,
        public: &ProxyPublicConfig,
        secret: &ProxySecretPayload,
    ) -> AppResult<ProxyConfigView> {
        let json_str = serde_json::to_string(public).map_err(|e| AppError::internal(e.to_string()))?;
        let secret_json =
            serde_json::to_string(secret).map_err(|e| AppError::internal(e.to_string()))?;
        let secret_enc = self.vault.seal(&secret_json).map_err(AppError::internal)?;

        sqlx::query(
            "UPDATE proxy_config SET mode = ?, config_json = ?, secret_enc = ?, updated_at = ? WHERE id = 1",
        )
        .bind(&public.mode)
        .bind(&json_str)
        .bind(&secret_enc)
        .bind(now_iso())
        .execute(&self.pool)
        .await?;

        self.get_proxy_config_view().await
    }

    // ==================== Mother Accounts ====================

    #[cfg(test)]
    pub async fn import_mothers(&self, content: &str) -> AppResult<ImportAccountsResult> {
        self.import_mothers_with_options(content, false).await
    }

    pub async fn import_mothers_with_options(
        &self,
        content: &str,
        update_existing: bool,
    ) -> AppResult<ImportAccountsResult> {
        let parsed = parse_account_lines(content);
        let mut tx = self.pool.begin().await?;
        let existing_rows = sqlx::query("SELECT id, email FROM mother_accounts")
            .fetch_all(&mut *tx)
            .await?;
        let mut existing_by_email: HashMap<String, String> = existing_rows
            .into_iter()
            .map(|r| (r.get::<String, _>("email"), r.get::<String, _>("id")))
            .collect();
        let mut seen_in_batch: HashSet<String> = HashSet::new();

        let mut imported = 0usize;
        let mut updated = 0usize;
        let mut duplicate = 0usize;
        let mut invalid = 0usize;
        let mut without_totp = 0usize;
        let mut with_pickup_url = 0usize;
        let mut imported_ids = Vec::new();
        let mut rows = Vec::with_capacity(parsed.len());
        let now = now_iso();

        for item in parsed {
            if let Some(err) = item.error {
                invalid += 1;
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: false,
                    has_pickup_url: false,
                    status: "invalid".into(),
                    reason: Some(err),
                });
                continue;
            }
            if !seen_in_batch.insert(item.email.clone()) {
                duplicate += 1;
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: item.totp_secret.is_some(),
                    has_pickup_url: item.pickup_url.is_some(),
                    status: "duplicate".into(),
                    reason: Some("导入文本内邮箱重复".into()),
                });
                continue;
            }

            if let Some(existing_id) = existing_by_email.get(&item.email).cloned() {
                if !update_existing {
                    duplicate += 1;
                    rows.push(ImportRowOutcome {
                        line: item.line,
                        email: item.email,
                        has_totp: item.totp_secret.is_some(),
                        has_pickup_url: item.pickup_url.is_some(),
                        status: "duplicate".into(),
                        reason: Some("母号已存在（勾选覆盖更新可刷新凭据）".into()),
                    });
                    continue;
                }
                let password_enc = self.vault.seal(&item.password).map_err(AppError::internal)?;
                sqlx::query(
                    "UPDATE mother_accounts SET password_enc = ?, session_enc = NULL, session_expires_at = NULL, updated_at = ? WHERE id = ?",
                )
                .bind(&password_enc)
                .bind(&now)
                .bind(&existing_id)
                .execute(&mut *tx)
                .await?;
                if let Some(ref t) = item.totp_secret {
                    let totp_enc = self.vault.seal(t).map_err(AppError::internal)?;
                    sqlx::query(
                        "UPDATE mother_accounts SET totp_enc = ?, has_totp = 1, updated_at = ? WHERE id = ?",
                    )
                    .bind(&totp_enc)
                    .bind(&now)
                    .bind(&existing_id)
                    .execute(&mut *tx)
                    .await?;
                }
                if let Some(ref u) = item.pickup_url {
                    with_pickup_url += 1;
                    let pickup_enc = self.vault.seal(u).map_err(AppError::internal)?;
                    sqlx::query(
                        "UPDATE mother_accounts SET pickup_url_enc = ?, has_pickup_url = 1, updated_at = ? WHERE id = ?",
                    )
                    .bind(&pickup_enc)
                    .bind(&now)
                    .bind(&existing_id)
                    .execute(&mut *tx)
                    .await?;
                }
                if let Some(ref rem) = item.remark {
                    sqlx::query("UPDATE mother_accounts SET remark = ?, updated_at = ? WHERE id = ?")
                        .bind(rem)
                        .bind(&now)
                        .bind(&existing_id)
                        .execute(&mut *tx)
                        .await?;
                }
                updated += 1;
                imported_ids.push(existing_id);
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: item.totp_secret.is_some(),
                    has_pickup_url: item.pickup_url.is_some(),
                    status: "updated".into(),
                    reason: Some("已覆盖更新凭据".into()),
                });
                continue;
            }

            let id = Uuid::new_v4().to_string();
            let password_enc = self.vault.seal(&item.password).map_err(AppError::internal)?;
            let totp_enc = match &item.totp_secret {
                Some(t) => Some(self.vault.seal(t).map_err(AppError::internal)?),
                None => {
                    without_totp += 1;
                    None
                }
            };
            let has_totp = if item.totp_secret.is_some() { 1 } else { 0 };
            let pickup_url_enc = match &item.pickup_url {
                Some(u) => {
                    with_pickup_url += 1;
                    Some(self.vault.seal(u).map_err(AppError::internal)?)
                }
                None => None,
            };
            let has_pickup_url = if item.pickup_url.is_some() { 1 } else { 0 };
            let remark = item.remark.unwrap_or_default();

            sqlx::query(
                "INSERT INTO mother_accounts (id, email, remark, password_enc, totp_enc, has_totp, pickup_url_enc, has_pickup_url, status, current_step, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending', 'pending', ?, ?)",
            )
            .bind(&id)
            .bind(&item.email)
            .bind(&remark)
            .bind(&password_enc)
            .bind(&totp_enc)
            .bind(has_totp)
            .bind(&pickup_url_enc)
            .bind(has_pickup_url)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            existing_by_email.insert(item.email.clone(), id.clone());
            imported += 1;
            imported_ids.push(id);
            rows.push(ImportRowOutcome {
                line: item.line,
                email: item.email,
                has_totp: item.totp_secret.is_some(),
                has_pickup_url: item.pickup_url.is_some(),
                status: "imported".into(),
                reason: None,
            });
        }

        tx.commit().await?;
        Ok(ImportAccountsResult {
            imported,
            updated,
            duplicate,
            invalid,
            without_totp,
            with_pickup_url,
            imported_ids,
            rows,
        })
    }

    pub async fn list_mothers(
        &self,
        search: Option<&str>,
        status_filter: Option<&str>,
    ) -> AppResult<Vec<MotherAccountView>> {
        let rows = sqlx::query(
            r#"
            SELECT
                m.id, m.email, m.remark, m.has_totp, m.has_pickup_url, m.session_expires_at, m.status, m.current_step,
                m.last_error_code, m.last_error_msg,
                m.bound_proxy_enc, m.bound_proxy_masked,
                m.sub2_status, m.sub2_step, m.sub2_json_enc, m.sub2_workspace_id,
                m.sub2_expires_at, m.sub2_updated_at, m.sub2_error, m.sub2_error_code, m.sub2_pushed_at,
                m.created_at, m.updated_at,
                (SELECT COUNT(*) FROM workspace_runs r WHERE r.mother_id = m.id AND r.platform_workspace_id IS NOT NULL) AS workspace_count,
                (SELECT COUNT(*) FROM workspace_run_children c JOIN workspace_runs r ON r.id = c.run_id WHERE r.mother_id = m.id AND c.step = 'owner' AND c.status = 'succeeded') AS owner_children_count
            FROM mother_accounts m
            ORDER BY m.created_at DESC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let ws_rows = sqlx::query(
            r#"
            SELECT
                r.id AS run_id, r.mother_id, r.platform_workspace_id, r.workspace_name,
                r.mother_role, r.seat_used, r.seat_limit, r.snapshot_json, r.target_count, r.status,
                r.error_code, r.error_msg, r.updated_at,
                (SELECT COUNT(*) FROM workspace_run_children c WHERE c.run_id = r.id AND c.step = 'owner' AND c.status = 'succeeded') AS owner_count,
                (SELECT COUNT(*) FROM workspace_run_children c WHERE c.run_id = r.id AND c.status != 'replaced' AND c.step IN ('invited', 'accepting', 'joined', 'owner')) AS invited_count,
                (SELECT COUNT(*) FROM workspace_run_children c WHERE c.run_id = r.id AND c.status = 'failed') AS failed_count
            FROM workspace_runs r
            WHERE r.platform_workspace_id IS NOT NULL
            ORDER BY r.created_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut ws_by_mother: HashMap<String, Vec<MotherWorkspaceSummary>> = HashMap::new();
        for wr in ws_rows {
            let mother_id: String = wr.get("mother_id");
            let ws_id: String = wr.get("platform_workspace_id");
            let ws_name: String = wr
                .get::<Option<String>, _>("workspace_name")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| ws_id.clone());
            let role: String = wr
                .get::<Option<String>, _>("mother_role")
                .unwrap_or_else(|| "unknown".into());
            let parsed_snap: Option<WorkspaceSnapshotCache> = wr
                .get::<Option<String>, _>("snapshot_json")
                .and_then(|raw| serde_json::from_str(&raw).ok());
            let updated_at: String = wr.get("updated_at");
            ws_by_mother
                .entry(mother_id)
                .or_default()
                .push(MotherWorkspaceSummary {
                    run_id: wr.get("run_id"),
                    platform_workspace_id: ws_id,
                    name: ws_name,
                    role,
                    seat_used: wr.get("seat_used"),
                    seat_limit: wr.get("seat_limit"),
                    member_count: parsed_snap
                        .as_ref()
                        .map(|s| s.members.iter().filter(|m| m.status == "listed").count() as i64),
                    pending_invites_count: parsed_snap
                        .as_ref()
                        .map(|s| s.held_seats_default.max(0) + s.pending_invites_default.max(0)),
                    held_seats_count: parsed_snap.as_ref().map(|s| s.held_seats_default.max(0)),
                    remaining_seats: parsed_snap
                        .as_ref()
                        .map(|s| s.remaining_default_seats.max(0)),
                    subscription_active: parsed_snap.as_ref().map(|s| s.subscription_active),
                    active_until: parsed_snap.as_ref().and_then(|s| s.active_until.clone()),
                    synced_at: parsed_snap
                        .as_ref()
                        .map(|s| s.synced_at.clone())
                        .or(Some(updated_at)),
                    owner_count: wr.get("owner_count"),
                    target_count: wr.get("target_count"),
                    invited_count: wr.get("invited_count"),
                    failed_count: wr.get("failed_count"),
                    status: wr.get("status"),
                    error_code: wr.get("error_code"),
                    error_msg: wr.get("error_msg"),
                });
        }

        let now = Utc::now();
        let search_lc = search.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
        let status_opt = status_filter.map(str::trim).filter(|s| !s.is_empty());

        let mut list = Vec::with_capacity(rows.len());
        for row in rows {
            let id: String = row.get("id");
            let email: String = row.get("email");
            let remark: String = row.get("remark");
            let status: String = row.get("status");
            let workspaces = ws_by_mother.remove(&id).unwrap_or_default();
            if let Some(ref q) = search_lc {
                let hit_ws = workspaces
                    .iter()
                    .any(|w| w.name.to_ascii_lowercase().contains(q));
                let hit_remark = remark.to_lowercase().contains(q);
                if !email.contains(q) && !hit_ws && !hit_remark {
                    continue;
                }
            }
            if let Some(st) = status_opt {
                if status != st {
                    continue;
                }
            }
            let session_expires_at: Option<String> = row.get("session_expires_at");
            let has_valid_session = session_expires_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|dt| dt.with_timezone(&Utc) > now);
            let bound_proxy_enc: Option<String> = row.get("bound_proxy_enc");
            let sub2_json_enc: Option<String> = row.get("sub2_json_enc");

            list.push(MotherAccountView {
                id,
                email,
                remark,
                has_totp: row.get::<i64, _>("has_totp") != 0,
                has_pickup_url: row.get::<i64, _>("has_pickup_url") != 0,
                has_valid_session,
                session_expires_at,
                status,
                current_step: row.get("current_step"),
                workspace_count: row.get("workspace_count"),
                owner_children_count: row.get("owner_children_count"),
                workspaces,
                last_error_code: row.get("last_error_code"),
                last_error_msg: row.get("last_error_msg"),
                bound_proxy_masked: row.get("bound_proxy_masked"),
                has_bound_proxy: bound_proxy_enc.as_deref().is_some_and(|s| !s.is_empty()),
                sub2_status: row.get("sub2_status"),
                sub2_step: row.get("sub2_step"),
                has_sub2_json: sub2_json_enc.as_deref().is_some_and(|s| !s.is_empty()),
                sub2_workspace_id: row.get("sub2_workspace_id"),
                sub2_expires_at: row.get("sub2_expires_at"),
                sub2_updated_at: row.get("sub2_updated_at"),
                sub2_error: row.get("sub2_error"),
                sub2_error_code: row.get("sub2_error_code"),
                sub2_pushed_at: row.get("sub2_pushed_at"),
                created_at: row.get("created_at"),
                updated_at: row.get("updated_at"),
            });
        }
        Ok(list)
    }

    pub async fn get_mother_material(&self, mother_id: &str) -> AppResult<AccountMaterial> {
        let row = sqlx::query(
            "SELECT id, email, password_enc, totp_enc, pickup_url_enc FROM mother_accounts WHERE id = ?",
        )
        .bind(mother_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::not_found("mother_not_found", "母号不存在"))?;

        let password = self
            .vault
            .open(&row.get::<String, _>("password_enc"))
            .map_err(AppError::internal)?;
        let totp_enc: Option<String> = row.get("totp_enc");
        let totp_secret = match totp_enc {
            Some(enc) if !enc.is_empty() => Some(self.vault.open(&enc).map_err(AppError::internal)?),
            _ => None,
        };
        let pickup_url_enc: Option<String> = row.get("pickup_url_enc");
        let pickup_url = match pickup_url_enc {
            Some(enc) if !enc.is_empty() => Some(self.vault.open(&enc).map_err(AppError::internal)?),
            _ => None,
        };

        Ok(AccountMaterial {
            id: row.get("id"),
            email: row.get("email"),
            password,
            totp_secret,
            pickup_url,
        })
    }

    pub async fn get_mother_session(&self, mother_id: &str) -> AppResult<Option<StoredPersonalSession>> {
        let row = sqlx::query(
            "SELECT session_enc, session_expires_at FROM mother_accounts WHERE id = ?",
        )
        .bind(mother_id)
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = row else { return Ok(None) };
        let Some(enc) = row.get::<Option<String>, _>("session_enc") else {
            return Ok(None);
        };
        let plain = match self.vault.open(&enc) {
            Ok(p) => p,
            Err(_) => return Ok(None),
        };
        let session: StoredPersonalSession = match serde_json::from_str(&plain) {
            Ok(s) => s,
            Err(_) => return Ok(None),
        };
        if let Ok(dt) = DateTime::parse_from_rfc3339(&session.expires_at) {
            if dt.with_timezone(&Utc) > Utc::now() + chrono::Duration::minutes(2) {
                return Ok(Some(session));
            }
        }
        Ok(None)
    }

    pub async fn save_mother_session(
        &self,
        mother_id: &str,
        session: &StoredPersonalSession,
    ) -> AppResult<()> {
        let json = serde_json::to_string(session).map_err(|e| AppError::internal(e.to_string()))?;
        let enc = self.vault.seal(&json).map_err(AppError::internal)?;
        sqlx::query(
            "UPDATE mother_accounts SET session_enc = ?, session_expires_at = ?, updated_at = ? WHERE id = ?",
        )
        .bind(&enc)
        .bind(&session.expires_at)
        .bind(now_iso())
        .bind(mother_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn clear_mother_session(&self, mother_id: &str) -> AppResult<()> {
        let now = now_iso();
        sqlx::query(
            "UPDATE mother_accounts SET session_enc = NULL, session_expires_at = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(&now)
        .bind(mother_id)
        .execute(&self.pool)
        .await?;
        let _ = self.clear_mother_workspace_accesses(mother_id).await;
        Ok(())
    }

    pub async fn update_mother_state(
        &self,
        mother_id: &str,
        status: &str,
        step: &str,
        error_code: Option<&str>,
        error_msg: Option<&str>,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE mother_accounts SET status = ?, current_step = ?, last_error_code = ?, last_error_msg = ?, updated_at = ? WHERE id = ?",
        )
        .bind(status)
        .bind(step)
        .bind(error_code)
        .bind(error_msg)
        .bind(now_iso())
        .bind(mother_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update_mother_material(
        &self,
        mother_id: &str,
        req: UpdateAccountMaterialRequest,
    ) -> AppResult<()> {
        let exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM mother_accounts WHERE id = ?")
                .bind(mother_id)
                .fetch_optional(&self.pool)
                .await?;
        if exists.is_none() {
            return Err(AppError::not_found("mother_not_found", "母号不存在"));
        }

        let now = now_iso();
        if let Some(pw) = req.password.as_deref() {
            if !pw.is_empty() {
                let enc = self.vault.seal(pw).map_err(AppError::internal)?;
                sqlx::query(
                    "UPDATE mother_accounts SET password_enc = ?, session_enc = NULL, session_expires_at = NULL, updated_at = ? WHERE id = ?",
                )
                .bind(&enc)
                .bind(&now)
                .bind(mother_id)
                .execute(&self.pool)
                .await?;
            }
        }

        if req.clear_totp {
            sqlx::query(
                "UPDATE mother_accounts SET totp_enc = NULL, has_totp = 0, session_enc = NULL, session_expires_at = NULL, updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(mother_id)
            .execute(&self.pool)
            .await?;
        } else if let Some(totp) = req.totp_secret.as_deref().map(str::trim) {
            if !totp.is_empty() {
                let norm = normalize_totp_secret(totp)
                    .ok_or_else(|| AppError::bad_request("invalid_totp", "2FA 密钥格式无效"))?;
                let enc = self.vault.seal(&norm).map_err(AppError::internal)?;
                sqlx::query(
                    "UPDATE mother_accounts SET totp_enc = ?, has_totp = 1, session_enc = NULL, session_expires_at = NULL, updated_at = ? WHERE id = ?",
                )
                .bind(&enc)
                .bind(&now)
                .bind(mother_id)
                .execute(&self.pool)
                .await?;
            }
        }

        if req.clear_pickup_url {
            sqlx::query(
                "UPDATE mother_accounts SET pickup_url_enc = NULL, has_pickup_url = 0, updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(mother_id)
            .execute(&self.pool)
            .await?;
        } else if let Some(raw_url) = req.pickup_url.as_deref().map(str::trim) {
            if !raw_url.is_empty() {
                let norm = normalize_pickup_url(raw_url)
                    .map_err(|msg| AppError::bad_request("invalid_pickup_url", msg))?;
                let enc = self.vault.seal(&norm).map_err(AppError::internal)?;
                sqlx::query(
                    "UPDATE mother_accounts SET pickup_url_enc = ?, has_pickup_url = 1, updated_at = ? WHERE id = ?",
                )
                .bind(&enc)
                .bind(&now)
                .bind(mother_id)
                .execute(&self.pool)
                .await?;
            }
        }

        if let Some(raw_remark) = req.remark.as_deref() {
            let trimmed: String = raw_remark.trim().chars().take(120).collect();
            sqlx::query("UPDATE mother_accounts SET remark = ?, updated_at = ? WHERE id = ?")
                .bind(&trimmed)
                .bind(&now)
                .bind(mother_id)
                .execute(&self.pool)
                .await?;
        }

        if req.clear_bound_proxy {
            sqlx::query(
                "UPDATE mother_accounts SET bound_proxy_enc = NULL, bound_proxy_masked = NULL, updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(mother_id)
            .execute(&self.pool)
            .await?;
        } else if let Some(raw_proxy) = req.bound_proxy_url.as_deref().map(str::trim) {
            if !raw_proxy.is_empty() {
                let norm = if raw_proxy.contains("://") {
                    raw_proxy.to_string()
                } else {
                    format!("http://{raw_proxy}")
                };
                let parsed = url::Url::parse(&norm).map_err(|_| {
                    AppError::bad_request(
                        "invalid_bound_proxy",
                        "单母号绑定代理地址无效，示例：http://127.0.0.1:10809 或 socks5h://user:pass@host:port",
                    )
                })?;
                if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h")
                    || parsed.host_str().is_none()
                {
                    return Err(AppError::bad_request(
                        "invalid_bound_proxy",
                        "单母号绑定代理仅支持 http/https/socks5/socks5h 协议",
                    ));
                }
                let enc = self.vault.seal(&norm).map_err(AppError::internal)?;
                let masked = mask_proxy_template(&norm);
                sqlx::query(
                    "UPDATE mother_accounts SET bound_proxy_enc = ?, bound_proxy_masked = ?, updated_at = ? WHERE id = ?",
                )
                .bind(&enc)
                .bind(&masked)
                .bind(&now)
                .bind(mother_id)
                .execute(&self.pool)
                .await?;
            }
        }

        Ok(())
    }

    /// 读取单母号专属绑定的固定代理 URL（未绑定返回 None，自动沿用全局母号通道）。
    pub async fn get_mother_bound_proxy(&self, mother_id: &str) -> AppResult<Option<String>> {
        let enc: Option<String> = sqlx::query_scalar(
            "SELECT bound_proxy_enc FROM mother_accounts WHERE id = ?",
        )
        .bind(mother_id)
        .fetch_optional(&self.pool)
        .await?
        .flatten();
        open_optional_vault(&self.vault, enc)
    }

    /// 更新母号本人 Sub2API OAuth 授权实时进度与错误码。
    pub async fn update_mother_sub2_progress(
        &self,
        mother_id: &str,
        status: &str,
        step: &str,
        error: Option<&str>,
        error_code: Option<&str>,
    ) -> AppResult<()> {
        let now = now_iso();
        sqlx::query(
            "UPDATE mother_accounts SET sub2_status = ?, sub2_step = ?, sub2_error = ?, sub2_error_code = ?, updated_at = ? WHERE id = ?",
        )
        .bind(status)
        .bind(step)
        .bind(error)
        .bind(error_code)
        .bind(&now)
        .bind(mother_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 保存母号本人授权拿到的 Sub2API JSON（AES-256-GCM 加密落盘）。
    pub async fn save_mother_sub2_json(
        &self,
        mother_id: &str,
        sub2_json: &str,
        workspace_id: Option<&str>,
        expires_at: Option<&str>,
    ) -> AppResult<()> {
        let enc = self.vault.seal(sub2_json).map_err(AppError::internal)?;
        let now = now_iso();
        sqlx::query(
            r#"
            UPDATE mother_accounts
            SET sub2_json_enc = ?,
                sub2_status = 'ready',
                sub2_step = 'done',
                sub2_workspace_id = ?,
                sub2_expires_at = ?,
                sub2_updated_at = ?,
                sub2_error = NULL,
                sub2_error_code = NULL,
                updated_at = ?
            WHERE id = ?
            "#,
        )
        .bind(&enc)
        .bind(workspace_id)
        .bind(expires_at)
        .bind(&now)
        .bind(&now)
        .bind(mother_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 读取母号本人已保存的 Sub2API JSON（自动解密）。
    pub async fn get_mother_sub2_json(&self, mother_id: &str) -> AppResult<(String, String)> {
        let row = sqlx::query("SELECT email, sub2_json_enc FROM mother_accounts WHERE id = ?")
            .bind(mother_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| AppError::not_found("mother_not_found", "母号不存在"))?;
        let email: String = row.get("email");
        let enc: Option<String> = row.get("sub2_json_enc");
        let Some(cipher) = enc.filter(|s| !s.is_empty()) else {
            return Err(AppError::bad_request(
                "mother_sub2_not_ready",
                "该母号尚未完成 Sub2API 授权，请先点击「授权母号 Sub2」获取 JSON",
            ));
        };
        let plain = self.vault.open(&cipher).map_err(AppError::internal)?;
        let tpl = self.get_settings().await?.sub2_export_template();
        let templated = crate::protocol::oauth::apply_sub2_export_template(&plain, &tpl)
            .unwrap_or(plain);
        Ok((email, templated))
    }

    /// 记录母号已直推 Sub2API 时间戳。
    pub async fn mark_mother_sub2_pushed(&self, mother_id: &str) -> AppResult<()> {
        let now = now_iso();
        sqlx::query("UPDATE mother_accounts SET sub2_pushed_at = ?, updated_at = ? WHERE id = ?")
            .bind(&now)
            .bind(&now)
            .bind(mother_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 查询母号名下首选已发现空间 ID（用于母号 Sub2 授权默认绑定 Team 空间）。
    pub async fn get_mother_primary_workspace_id(&self, mother_id: &str) -> AppResult<Option<String>> {
        let ws_id: Option<String> = sqlx::query_scalar(
            r#"
            SELECT platform_workspace_id
            FROM workspace_runs
            WHERE mother_id = ? AND platform_workspace_id IS NOT NULL AND platform_workspace_id != ''
            ORDER BY CASE WHEN mother_role = 'owner' THEN 0 ELSE 1 END, updated_at DESC
            LIMIT 1
            "#,
        )
        .bind(mother_id)
        .fetch_optional(&self.pool)
        .await?
        .flatten();
        Ok(ws_id)
    }

    pub async fn delete_mothers(&self, ids: &[String]) -> AppResult<usize> {
        let _guard = self.alloc_lock.lock().await;
        let mut tx = self.pool.begin().await?;
        // 拒绝删除正在运行中的母号，避免运行中流水线写库撞外键错误
        for id in ids {
            let running: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM workspace_runs WHERE mother_id = ? AND status = 'running'",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if running > 0 {
                return Err(AppError::conflict(
                    "mother_running",
                    "包含正在执行流水线的母号，请先等待当前任务结束后再删除",
                ));
            }
        }

        let now = now_iso();
        let mut deleted = 0usize;
        for id in ids {
            // 先把关联在未完成任务里的子号释放回空闲池（已成 owner 的子号保留 owner 状态）
            sqlx::query(
                r#"
                UPDATE child_accounts SET pool_status = 'idle', updated_at = ?
                WHERE pool_status = 'assigned' AND id IN (
                    SELECT c.child_id FROM workspace_run_children c
                    JOIN workspace_runs r ON r.id = c.run_id
                    WHERE r.mother_id = ? AND c.step != 'owner' AND c.status != 'replaced'
                )
                "#,
            )
            .bind(&now)
            .bind(id)
            .execute(&mut *tx)
            .await?;

            let res = sqlx::query("DELETE FROM mother_accounts WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            deleted += res.rows_affected() as usize;
        }
        tx.commit().await?;
        Ok(deleted)
    }

    // ==================== Child Accounts ====================

    #[cfg(test)]
    pub async fn import_children(&self, content: &str) -> AppResult<ImportAccountsResult> {
        self.import_children_with_options(content, false).await
    }

    pub async fn import_children_with_options(
        &self,
        content: &str,
        update_existing: bool,
    ) -> AppResult<ImportAccountsResult> {
        let parsed = parse_account_lines(content);
        let mut tx = self.pool.begin().await?;
        let existing_rows = sqlx::query("SELECT id, email FROM child_accounts")
            .fetch_all(&mut *tx)
            .await?;
        let mut existing_by_email: HashMap<String, String> = existing_rows
            .into_iter()
            .map(|r| (r.get::<String, _>("email"), r.get::<String, _>("id")))
            .collect();
        let mut seen_in_batch: HashSet<String> = HashSet::new();

        let mut imported = 0usize;
        let mut updated = 0usize;
        let mut duplicate = 0usize;
        let mut invalid = 0usize;
        let mut without_totp = 0usize;
        let mut with_pickup_url = 0usize;
        let mut imported_ids = Vec::new();
        let mut rows = Vec::with_capacity(parsed.len());
        let now = now_iso();

        for item in parsed {
            if let Some(err) = item.error {
                invalid += 1;
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: false,
                    has_pickup_url: false,
                    status: "invalid".into(),
                    reason: Some(err),
                });
                continue;
            }
            if !seen_in_batch.insert(item.email.clone()) {
                duplicate += 1;
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: item.totp_secret.is_some(),
                    has_pickup_url: item.pickup_url.is_some(),
                    status: "duplicate".into(),
                    reason: Some("导入文本内邮箱重复".into()),
                });
                continue;
            }

            if let Some(existing_id) = existing_by_email.get(&item.email).cloned() {
                if !update_existing {
                    duplicate += 1;
                    rows.push(ImportRowOutcome {
                        line: item.line,
                        email: item.email,
                        has_totp: item.totp_secret.is_some(),
                        has_pickup_url: item.pickup_url.is_some(),
                        status: "duplicate".into(),
                        reason: Some("子号已存在（勾选覆盖更新可刷新凭据）".into()),
                    });
                    continue;
                }
                let password_enc = self.vault.seal(&item.password).map_err(AppError::internal)?;
                sqlx::query(
                    "UPDATE child_accounts SET password_enc = ?, session_enc = NULL, session_expires_at = NULL, pool_status = CASE WHEN pool_status = 'invalid' THEN 'idle' ELSE pool_status END, updated_at = ? WHERE id = ?",
                )
                .bind(&password_enc)
                .bind(&now)
                .bind(&existing_id)
                .execute(&mut *tx)
                .await?;
                if let Some(ref t) = item.totp_secret {
                    let totp_enc = self.vault.seal(t).map_err(AppError::internal)?;
                    sqlx::query(
                        "UPDATE child_accounts SET totp_enc = ?, has_totp = 1, updated_at = ? WHERE id = ?",
                    )
                    .bind(&totp_enc)
                    .bind(&now)
                    .bind(&existing_id)
                    .execute(&mut *tx)
                    .await?;
                }
                if let Some(ref u) = item.pickup_url {
                    with_pickup_url += 1;
                    let pickup_enc = self.vault.seal(u).map_err(AppError::internal)?;
                    sqlx::query(
                        "UPDATE child_accounts SET pickup_url_enc = ?, has_pickup_url = 1, updated_at = ? WHERE id = ?",
                    )
                    .bind(&pickup_enc)
                    .bind(&now)
                    .bind(&existing_id)
                    .execute(&mut *tx)
                    .await?;
                }
                if let Some(ref rem) = item.remark {
                    sqlx::query("UPDATE child_accounts SET remark = ?, updated_at = ? WHERE id = ?")
                        .bind(rem)
                        .bind(&now)
                        .bind(&existing_id)
                        .execute(&mut *tx)
                        .await?;
                }
                updated += 1;
                imported_ids.push(existing_id);
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: item.totp_secret.is_some(),
                    has_pickup_url: item.pickup_url.is_some(),
                    status: "updated".into(),
                    reason: Some("已覆盖更新凭据".into()),
                });
                continue;
            }

            let id = Uuid::new_v4().to_string();
            let password_enc = self.vault.seal(&item.password).map_err(AppError::internal)?;
            let totp_enc = match &item.totp_secret {
                Some(t) => Some(self.vault.seal(t).map_err(AppError::internal)?),
                None => {
                    without_totp += 1;
                    None
                }
            };
            let has_totp = if item.totp_secret.is_some() { 1 } else { 0 };
            let pickup_url_enc = match &item.pickup_url {
                Some(u) => {
                    with_pickup_url += 1;
                    Some(self.vault.seal(u).map_err(AppError::internal)?)
                }
                None => None,
            };
            let has_pickup_url = if item.pickup_url.is_some() { 1 } else { 0 };
            let remark = item.remark.unwrap_or_default();

            sqlx::query(
                "INSERT INTO child_accounts (id, email, remark, password_enc, totp_enc, has_totp, pickup_url_enc, has_pickup_url, pool_status, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'idle', ?, ?)",
            )
            .bind(&id)
            .bind(&item.email)
            .bind(&remark)
            .bind(&password_enc)
            .bind(&totp_enc)
            .bind(has_totp)
            .bind(&pickup_url_enc)
            .bind(has_pickup_url)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            existing_by_email.insert(item.email.clone(), id.clone());
            imported += 1;
            imported_ids.push(id);
            rows.push(ImportRowOutcome {
                line: item.line,
                email: item.email,
                has_totp: item.totp_secret.is_some(),
                has_pickup_url: item.pickup_url.is_some(),
                status: "imported".into(),
                reason: None,
            });
        }

        tx.commit().await?;
        Ok(ImportAccountsResult {
            imported,
            updated,
            duplicate,
            invalid,
            without_totp,
            with_pickup_url,
            imported_ids,
            rows,
        })
    }

    pub async fn list_children(
        &self,
        search: Option<&str>,
        pool_status_filter: Option<&str>,
    ) -> AppResult<Vec<ChildAccountView>> {
        let rows = sqlx::query(
            r#"
            SELECT
                c.id, c.email, c.remark, c.has_totp, c.has_pickup_url, c.session_expires_at, c.pool_status,
                c.health_status, c.health_plan_type, c.health_checked_at, c.health_error,
                c.sub2_status, c.sub2_step, c.sub2_json_enc, c.sub2_workspace_id, c.sub2_expires_at,
                c.sub2_updated_at, c.sub2_error, c.sub2_error_code, c.sub2_pushed_at,
                c.created_at, c.updated_at,
                rc.run_id, rc.step AS child_step, rc.status AS child_run_status, rc.error_code, rc.error_msg,
                r.workspace_name, r.platform_workspace_id, m.email AS mother_email
            FROM child_accounts c
            LEFT JOIN workspace_run_children rc ON rc.id = (
                SELECT rc2.id FROM workspace_run_children rc2
                WHERE rc2.child_id = c.id AND rc2.status != 'replaced'
                ORDER BY rc2.updated_at DESC LIMIT 1
            )
            LEFT JOIN workspace_runs r ON r.id = rc.run_id
            LEFT JOIN mother_accounts m ON m.id = r.mother_id
            ORDER BY c.created_at DESC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let now = Utc::now();
        let search_lc = search.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
        let status_opt = pool_status_filter.map(str::trim).filter(|s| !s.is_empty());

        let mut list = Vec::with_capacity(rows.len());
        for row in rows {
            let email: String = row.get("email");
            let remark: String = row.get("remark");
            let pool_status: String = row.get("pool_status");
            let mother_email: Option<String> = row.get("mother_email");
            let workspace_name: Option<String> = row.get("workspace_name");
            if let Some(ref q) = search_lc {
                let matched = email.to_ascii_lowercase().contains(q)
                    || remark.to_lowercase().contains(q)
                    || mother_email
                        .as_deref()
                        .is_some_and(|m| m.to_ascii_lowercase().contains(q))
                    || workspace_name
                        .as_deref()
                        .is_some_and(|w| w.to_ascii_lowercase().contains(q));
                if !matched {
                    continue;
                }
            }
            if let Some(st) = status_opt {
                if pool_status != st {
                    continue;
                }
            }
            let session_expires_at: Option<String> = row.get("session_expires_at");
            let has_valid_session = session_expires_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|dt| dt.with_timezone(&Utc) > now);
            let sub2_json_enc: Option<String> = row.get("sub2_json_enc");
            let has_sub2_json = sub2_json_enc.as_deref().is_some_and(|s| !s.is_empty());

            list.push(ChildAccountView {
                id: row.get("id"),
                email,
                remark,
                has_totp: row.get::<i64, _>("has_totp") != 0,
                has_pickup_url: row.get::<i64, _>("has_pickup_url") != 0,
                has_valid_session,
                pool_status,
                health_status: row.get("health_status"),
                health_plan_type: row.get("health_plan_type"),
                health_checked_at: row.get("health_checked_at"),
                health_error: row.get("health_error"),
                run_id: row.get("run_id"),
                mother_email,
                workspace_name,
                platform_workspace_id: row.get("platform_workspace_id"),
                child_step: row.get("child_step"),
                child_run_status: row.get("child_run_status"),
                error_code: row.get("error_code"),
                error_msg: row.get("error_msg"),
                sub2_status: row.get("sub2_status"),
                sub2_step: row.get("sub2_step"),
                has_sub2_json,
                sub2_workspace_id: row.get("sub2_workspace_id"),
                sub2_expires_at: row.get("sub2_expires_at"),
                sub2_updated_at: row.get("sub2_updated_at"),
                sub2_error: row.get("sub2_error"),
                sub2_error_code: row.get("sub2_error_code"),
                sub2_pushed_at: row.get("sub2_pushed_at"),
                created_at: row.get("created_at"),
                updated_at: row.get("updated_at"),
            });
        }
        Ok(list)
    }

    /// 查询子号最近一条有效空间流水线上下文（用于在子号池页单独触发 Sub2 授权时自动绑定其 Team 空间并关联日志）。
    pub async fn get_child_workspace_context(
        &self,
        child_id: &str,
    ) -> AppResult<(Option<String>, Option<String>, Option<String>, Option<String>)> {
        let row = sqlx::query(
            r#"
            SELECT rc.run_id, r.mother_id, m.email AS mother_email, r.platform_workspace_id
            FROM workspace_run_children rc
            JOIN workspace_runs r ON r.id = rc.run_id
            JOIN mother_accounts m ON m.id = r.mother_id
            WHERE rc.child_id = ? AND rc.status != 'replaced'
            ORDER BY rc.updated_at DESC
            LIMIT 1
            "#,
        )
        .bind(child_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(match row {
            Some(r) => (
                r.get("run_id"),
                r.get("mother_id"),
                r.get("mother_email"),
                r.get("platform_workspace_id"),
            ),
            None => (None, None, None, None),
        })
    }

    /// 实时更新子号 Sub2API OAuth 授权状态、当前阶段与归一化诊断码（驱动进度条与失败归类）。
    pub async fn update_child_sub2_progress(
        &self,
        child_id: &str,
        status: &str,
        step: &str,
        error: Option<&str>,
        error_code: Option<&str>,
    ) -> AppResult<()> {
        let now = now_iso();
        sqlx::query(
            "UPDATE child_accounts SET sub2_status = ?, sub2_step = ?, sub2_error = ?, sub2_error_code = ?, updated_at = ? WHERE id = ?",
        )
        .bind(status)
        .bind(step)
        .bind(error)
        .bind(error_code)
        .bind(&now)
        .bind(child_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 写入子号存活性 / 封号 / 掉车体检结果。
    pub async fn update_child_health(
        &self,
        child_id: &str,
        health_status: &str,
        plan_type: Option<&str>,
        error: Option<&str>,
    ) -> AppResult<()> {
        let now = now_iso();
        sqlx::query(
            "UPDATE child_accounts SET health_status = ?, health_plan_type = ?, health_checked_at = ?, health_error = ?, updated_at = ? WHERE id = ?",
        )
        .bind(health_status)
        .bind(plan_type)
        .bind(&now)
        .bind(error)
        .bind(&now)
        .bind(child_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 标记指定子号集合已成功直推至 Sub2API。
    pub async fn mark_children_sub2_pushed(&self, child_ids: &[String]) -> AppResult<()> {
        let now = now_iso();
        for cid in child_ids {
            sqlx::query(
                "UPDATE child_accounts SET sub2_pushed_at = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(&now)
            .bind(cid)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    /// 查询即将在 `within_hours` 小时内到期或已过期的已授权子号 ID 列表（供定时自动续期或手动一键续期）。
    pub async fn list_expiring_sub2_child_ids(&self, within_hours: i64) -> AppResult<Vec<String>> {
        let rows = sqlx::query(
            "SELECT id, sub2_expires_at FROM child_accounts WHERE sub2_status = 'ready' AND sub2_json_enc IS NOT NULL AND sub2_json_enc != ''",
        )
        .fetch_all(&self.pool)
        .await?;
        let cutoff = Utc::now() + chrono::Duration::hours(within_hours.max(1));
        let mut ids = Vec::new();
        for row in rows {
            let exp: Option<String> = row.get("sub2_expires_at");
            let is_expiring = match exp.as_deref() {
                Some(raw) => DateTime::parse_from_rfc3339(raw)
                    .map(|dt| dt.with_timezone(&Utc) <= cutoff)
                    .unwrap_or(false),
                None => false,
            };
            if is_expiring {
                ids.push(row.get("id"));
            }
        }
        Ok(ids)
    }

    /// 批量停止当前所有处于 `authorizing` 中的子号授权（保留已入库 JSON 的子号为 `ready`，其余恢复为 `none`）。
    pub async fn reset_authorizing_children_sub2(&self) -> AppResult<usize> {
        let now = now_iso();
        let res = sqlx::query(
            r#"
            UPDATE child_accounts
            SET sub2_status = CASE WHEN sub2_json_enc IS NOT NULL AND sub2_json_enc != '' THEN 'ready' ELSE 'none' END,
                sub2_step = CASE WHEN sub2_json_enc IS NOT NULL AND sub2_json_enc != '' THEN 'done' ELSE 'idle' END,
                sub2_error = NULL,
                updated_at = ?
            WHERE sub2_status = 'authorizing'
            "#,
        )
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() as usize)
    }

    /// 若单个子号仍处于 `authorizing` 状态，按其是否已有已入库 JSON 恢复为 `ready` 或 `none`（用于取消后安全退出）。
    pub async fn reset_single_child_sub2_if_authorizing(&self, child_id: &str) -> AppResult<()> {
        let now = now_iso();
        sqlx::query(
            r#"
            UPDATE child_accounts
            SET sub2_status = CASE WHEN sub2_json_enc IS NOT NULL AND sub2_json_enc != '' THEN 'ready' ELSE 'none' END,
                sub2_step = CASE WHEN sub2_json_enc IS NOT NULL AND sub2_json_enc != '' THEN 'done' ELSE 'idle' END,
                sub2_error = NULL,
                updated_at = ?
            WHERE id = ? AND sub2_status = 'authorizing'
            "#,
        )
        .bind(&now)
        .bind(child_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 将子号授权拿到的完整 `sub2api-data` v1 JSON 经 AES-256-GCM 加密持久化写入 SQLite。
    pub async fn save_child_sub2_json(
        &self,
        child_id: &str,
        sub2_json: &str,
        workspace_id: Option<&str>,
        expires_at: Option<&str>,
    ) -> AppResult<()> {
        let enc = self.vault.seal(sub2_json).map_err(AppError::internal)?;
        let now = now_iso();
        sqlx::query(
            r#"
            UPDATE child_accounts
            SET sub2_json_enc = ?,
                sub2_status = 'ready',
                sub2_step = 'done',
                sub2_workspace_id = ?,
                sub2_expires_at = ?,
                sub2_updated_at = ?,
                sub2_error = NULL,
                sub2_error_code = NULL,
                updated_at = ?
            WHERE id = ?
            "#,
        )
        .bind(&enc)
        .bind(workspace_id)
        .bind(expires_at)
        .bind(&now)
        .bind(&now)
        .bind(child_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 读取单个子号已持久化保存的 Sub2API JSON（自动解密）。
    pub async fn get_child_sub2_json(&self, child_id: &str) -> AppResult<(String, String)> {
        let row = sqlx::query("SELECT email, sub2_json_enc FROM child_accounts WHERE id = ?")
            .bind(child_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| AppError::not_found("child_not_found", "子号不存在"))?;

        let email: String = row.get("email");
        let enc: Option<String> = row.get("sub2_json_enc");
        let Some(cipher) = enc.filter(|s| !s.is_empty()) else {
            return Err(AppError::bad_request(
                "sub2_not_ready",
                "该子号尚未完成 Sub2API 授权，请先点击「授权 Sub2」获取 JSON",
            ));
        };
        let plain = self.vault.open(&cipher).map_err(AppError::internal)?;
        let tpl = self.get_settings().await?.sub2_export_template();
        let templated = crate::protocol::oauth::apply_sub2_export_template(&plain, &tpl)
            .unwrap_or(plain);
        Ok((email, templated))
    }

    /// 批量合并导出多个子号（或指定空间流水线下全部已授权子号）的 Sub2API JSON 文件，并实时套用最新导出模板参数。
    pub async fn export_children_sub2_bundle(
        &self,
        child_ids: Option<&[String]>,
        run_id: Option<&str>,
    ) -> AppResult<(usize, Vec<String>, String)> {
        let rows = if let Some(rid) = run_id.filter(|s| !s.trim().is_empty()) {
            sqlx::query(
                r#"
                SELECT c.id, c.sub2_json_enc
                FROM workspace_run_children rc
                JOIN child_accounts c ON c.id = rc.child_id
                WHERE rc.run_id = ? AND rc.status != 'replaced'
                  AND c.sub2_json_enc IS NOT NULL AND c.sub2_json_enc != ''
                ORDER BY rc.ordinal ASC
                "#,
            )
            .bind(rid)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT id, sub2_json_enc
                FROM child_accounts
                WHERE sub2_json_enc IS NOT NULL AND sub2_json_enc != ''
                ORDER BY created_at ASC
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        };

        let filter: Option<HashSet<&str>> =
            child_ids.map(|list| list.iter().map(String::as_str).collect());

        let mut exported_ids = Vec::new();
        let mut jsons = Vec::new();
        for row in rows {
            let id: String = row.get("id");
            if let Some(ref set) = filter {
                if !set.contains(id.as_str()) {
                    continue;
                }
            }
            let enc: String = row.get("sub2_json_enc");
            let plain = self.vault.open(&enc).map_err(AppError::internal)?;
            exported_ids.push(id);
            jsons.push(plain);
        }

        if jsons.is_empty() {
            return Err(AppError::bad_request(
                "sub2_export_empty",
                "没有找到已授权就绪的子号 Sub2API JSON，请先执行授权获取",
            ));
        }

        let count = jsons.len();
        let tpl = self.get_settings().await?.sub2_export_template();
        let merged = crate::protocol::oauth::merge_sub2_bundles_with_template(&jsons, &tpl)
            .map_err(AppError::internal)?;
        Ok((count, exported_ids, merged))
    }

    /// 读取单子号已入库的 Sub2 JSON 与元信息（供前端弹窗预览与一键复制）。
    pub async fn get_child_sub2_preview(&self, child_id: &str) -> AppResult<ChildSub2PreviewResponse> {
        let row = sqlx::query(
            "SELECT email, sub2_json_enc, sub2_workspace_id, sub2_expires_at, sub2_updated_at FROM child_accounts WHERE id = ?",
        )
        .bind(child_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::not_found("child_not_found", "子号不存在"))?;

        let email: String = row.get("email");
        let enc: Option<String> = row.get("sub2_json_enc");
        let Some(cipher) = enc.filter(|s| !s.is_empty()) else {
            return Err(AppError::bad_request(
                "sub2_not_ready",
                "该子号尚未完成 Sub2API 授权，请先点击「授权 Sub2」获取 JSON",
            ));
        };
        let plain = self.vault.open(&cipher).map_err(AppError::internal)?;
        let tpl = self.get_settings().await?.sub2_export_template();
        let json = crate::protocol::oauth::apply_sub2_export_template(&plain, &tpl)
            .unwrap_or(plain);
        Ok(ChildSub2PreviewResponse {
            email,
            json,
            workspace_id: row.get("sub2_workspace_id"),
            expires_at: row.get("sub2_expires_at"),
            updated_at: row.get("sub2_updated_at"),
        })
    }

    /// 查找指定子号所绑定的有效母号空间流水线，供「异常子号一键从母号空间移除腾位」使用。
    pub async fn get_child_eviction_target(&self, child_id: &str) -> AppResult<(String, String, String)> {
        let row = sqlx::query(
            r#"
            SELECT rc.run_id, COALESCE(rc.platform_member_id, '') AS member_id, c.email
            FROM workspace_run_children rc
            JOIN child_accounts c ON c.id = rc.child_id
            WHERE rc.child_id = ? AND rc.status != 'replaced'
            ORDER BY rc.updated_at DESC
            LIMIT 1
            "#,
        )
        .bind(child_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| {
            AppError::bad_request(
                "child_no_workspace",
                "该子号未绑定到任何母号空间，无需执行空间移除",
            )
        })?;
        Ok((row.get("run_id"), row.get("member_id"), row.get("email")))
    }

    /// 导出单个子号的原始导入格式凭据行（`账号----密码----2FA----取件URL`）。
    pub async fn export_single_child_material_line(
        &self,
        child_id: &str,
    ) -> AppResult<(String, String)> {
        let mat = self.get_child_material(child_id).await?;
        let line = format_account_export_line(
            &mat.email,
            &mat.password,
            mat.totp_secret.as_deref(),
            mat.pickup_url.as_deref(),
        );
        Ok((mat.email, line.trim_end_matches(&['\r', '\n'][..]).to_string()))
    }

    pub async fn get_child_material(&self, child_id: &str) -> AppResult<AccountMaterial> {
        let row = sqlx::query(
            "SELECT id, email, password_enc, totp_enc, pickup_url_enc FROM child_accounts WHERE id = ?",
        )
        .bind(child_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::not_found("child_not_found", "子号不存在"))?;

        let password = self
            .vault
            .open(&row.get::<String, _>("password_enc"))
            .map_err(AppError::internal)?;
        let totp_enc: Option<String> = row.get("totp_enc");
        let totp_secret = match totp_enc {
            Some(enc) if !enc.is_empty() => Some(self.vault.open(&enc).map_err(AppError::internal)?),
            _ => None,
        };
        let pickup_url_enc: Option<String> = row.get("pickup_url_enc");
        let pickup_url = match pickup_url_enc {
            Some(enc) if !enc.is_empty() => Some(self.vault.open(&enc).map_err(AppError::internal)?),
            _ => None,
        };

        Ok(AccountMaterial {
            id: row.get("id"),
            email: row.get("email"),
            password,
            totp_secret,
            pickup_url,
        })
    }

    pub async fn get_child_session(&self, child_id: &str) -> AppResult<Option<StoredPersonalSession>> {
        let row = sqlx::query("SELECT session_enc FROM child_accounts WHERE id = ?")
            .bind(child_id)
            .fetch_optional(&self.pool)
            .await?;

        let Some(row) = row else { return Ok(None) };
        let Some(enc) = row.get::<Option<String>, _>("session_enc") else {
            return Ok(None);
        };
        let plain = match self.vault.open(&enc) {
            Ok(p) => p,
            Err(_) => return Ok(None),
        };
        let session: StoredPersonalSession = match serde_json::from_str(&plain) {
            Ok(s) => s,
            Err(_) => return Ok(None),
        };
        if let Ok(dt) = DateTime::parse_from_rfc3339(&session.expires_at) {
            if dt.with_timezone(&Utc) > Utc::now() + chrono::Duration::minutes(2) {
                return Ok(Some(session));
            }
        }
        Ok(None)
    }

    pub async fn save_child_session(
        &self,
        child_id: &str,
        session: &StoredPersonalSession,
    ) -> AppResult<()> {
        let json = serde_json::to_string(session).map_err(|e| AppError::internal(e.to_string()))?;
        let enc = self.vault.seal(&json).map_err(AppError::internal)?;
        sqlx::query(
            "UPDATE child_accounts SET session_enc = ?, session_expires_at = ?, updated_at = ? WHERE id = ?",
        )
        .bind(&enc)
        .bind(&session.expires_at)
        .bind(now_iso())
        .bind(child_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn clear_child_session(&self, child_id: &str) -> AppResult<()> {
        sqlx::query(
            "UPDATE child_accounts SET session_enc = NULL, session_expires_at = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(now_iso())
        .bind(child_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update_child_pool_status(&self, child_id: &str, pool_status: &str) -> AppResult<()> {
        sqlx::query("UPDATE child_accounts SET pool_status = ?, updated_at = ? WHERE id = ?")
            .bind(pool_status)
            .bind(now_iso())
            .bind(child_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn update_child_material(
        &self,
        child_id: &str,
        req: UpdateAccountMaterialRequest,
    ) -> AppResult<()> {
        let exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM child_accounts WHERE id = ?")
                .bind(child_id)
                .fetch_optional(&self.pool)
                .await?;
        if exists.is_none() {
            return Err(AppError::not_found("child_not_found", "子号不存在"));
        }

        let now = now_iso();
        if let Some(pw) = req.password.as_deref() {
            if !pw.is_empty() {
                let enc = self.vault.seal(pw).map_err(AppError::internal)?;
                sqlx::query(
                    "UPDATE child_accounts SET password_enc = ?, session_enc = NULL, session_expires_at = NULL, pool_status = CASE WHEN pool_status = 'invalid' THEN 'idle' ELSE pool_status END, updated_at = ? WHERE id = ?",
                )
                .bind(&enc)
                .bind(&now)
                .bind(child_id)
                .execute(&self.pool)
                .await?;
            }
        }

        if req.clear_totp {
            sqlx::query(
                "UPDATE child_accounts SET totp_enc = NULL, has_totp = 0, session_enc = NULL, session_expires_at = NULL, pool_status = CASE WHEN pool_status = 'invalid' THEN 'idle' ELSE pool_status END, updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(child_id)
            .execute(&self.pool)
            .await?;
        } else if let Some(totp) = req.totp_secret.as_deref().map(str::trim) {
            if !totp.is_empty() {
                let norm = normalize_totp_secret(totp)
                    .ok_or_else(|| AppError::bad_request("invalid_totp", "2FA 密钥格式无效"))?;
                let enc = self.vault.seal(&norm).map_err(AppError::internal)?;
                sqlx::query(
                    "UPDATE child_accounts SET totp_enc = ?, has_totp = 1, session_enc = NULL, session_expires_at = NULL, pool_status = CASE WHEN pool_status = 'invalid' THEN 'idle' ELSE pool_status END, updated_at = ? WHERE id = ?",
                )
                .bind(&enc)
                .bind(&now)
                .bind(child_id)
                .execute(&self.pool)
                .await?;
            }
        }
        if req.clear_pickup_url {
            sqlx::query(
                "UPDATE child_accounts SET pickup_url_enc = NULL, has_pickup_url = 0, pool_status = CASE WHEN pool_status = 'invalid' THEN 'idle' ELSE pool_status END, updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(child_id)
            .execute(&self.pool)
            .await?;
        } else if let Some(raw_url) = req.pickup_url.as_deref().map(str::trim) {
            if !raw_url.is_empty() {
                let norm = normalize_pickup_url(raw_url)
                    .map_err(|msg| AppError::bad_request("invalid_pickup_url", msg))?;
                let enc = self.vault.seal(&norm).map_err(AppError::internal)?;
                sqlx::query(
                    "UPDATE child_accounts SET pickup_url_enc = ?, has_pickup_url = 1, session_enc = NULL, session_expires_at = NULL, pool_status = CASE WHEN pool_status = 'invalid' THEN 'idle' ELSE pool_status END, updated_at = ? WHERE id = ?",
                )
                .bind(&enc)
                .bind(&now)
                .bind(child_id)
                .execute(&self.pool)
                .await?;
            }
        }
        if let Some(raw_remark) = req.remark.as_deref() {
            let trimmed: String = raw_remark.trim().chars().take(120).collect();
            sqlx::query("UPDATE child_accounts SET remark = ?, updated_at = ? WHERE id = ?")
                .bind(&trimmed)
                .bind(&now)
                .bind(child_id)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    pub async fn delete_children(&self, ids: &[String]) -> AppResult<usize> {
        let _guard = self.alloc_lock.lock().await;
        let mut tx = self.pool.begin().await?;
        for id in ids {
            let active: i64 = sqlx::query_scalar(
                r#"
                SELECT COUNT(*) FROM workspace_run_children rc
                JOIN workspace_runs r ON r.id = rc.run_id
                WHERE rc.child_id = ? AND rc.status != 'replaced' AND r.status = 'running'
                "#,
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            if active > 0 {
                return Err(AppError::conflict(
                    "child_running",
                    "包含正在运行空间中的子号，请等待当前任务结束后再删除",
                ));
            }
        }
        let mut deleted = 0usize;
        for id in ids {
            let res = sqlx::query("DELETE FROM child_accounts WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            deleted += res.rows_affected() as usize;
        }
        tx.commit().await?;
        Ok(deleted)
    }

    /// 统计空间里已出现的邮箱中，有多少真正属于我方子号池且可被本 run 认领（不含外部陌生人或已被其他活跃 run 占用的子号）。
    pub async fn count_claimable_pool_children(
        &self,
        run_id: &str,
        workspace_emails: &[String],
    ) -> AppResult<usize> {
        let mut unique_emails = HashSet::new();
        for raw in workspace_emails {
            let e = raw.trim().to_ascii_lowercase();
            if !e.is_empty() {
                unique_emails.insert(e);
            }
        }
        let mut count = 0usize;
        for email in unique_emails {
            let candidate: Option<String> = sqlx::query_scalar(
                "SELECT id FROM child_accounts WHERE email = ? AND pool_status IN ('idle', 'assigned')",
            )
            .bind(&email)
            .fetch_optional(&self.pool)
            .await?;
            let Some(child_id) = candidate else {
                continue;
            };
            let already_or_occupied: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM workspace_run_children WHERE child_id = ? AND (run_id = ? OR status != 'replaced')",
            )
            .bind(&child_id)
            .bind(run_id)
            .fetch_one(&self.pool)
            .await?;
            if already_or_occupied == 0 {
                count += 1;
            }
        }
        Ok(count)
    }

    // ==================== Workspace Runs & Atomic Child Pool Allocation ====================

    /// 为待运行母号创建或复用排队任务，返回新入队的 run ID 列表。
    pub async fn enqueue_mother_runs(
        &self,
        mother_ids: &[String],
        run_mode: &str,
        default_seats: i64,
    ) -> AppResult<Vec<String>> {
        let _guard = self.alloc_lock.lock().await;
        let now = now_iso();
        let mut created_or_requeued = Vec::new();
        let mut tx = self.pool.begin().await?;

        for mother_id in mother_ids {
            // 若该母号已有运行中或排队中的任务，直接跳过避免重复并发
            let active_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM workspace_runs WHERE mother_id = ? AND status IN ('queued', 'running')",
            )
            .bind(mother_id)
            .fetch_one(&mut *tx)
            .await?;
            if active_count > 0 {
                continue;
            }

            // 如果之前存在未完成（paused/failed/partial/skipped）或仅发现完成的任务，直接复用到 queued 以便断点续跑
            let resumable = sqlx::query(
                "SELECT id FROM workspace_runs WHERE mother_id = ? AND status IN ('paused', 'failed', 'partial', 'discovered', 'skipped') ORDER BY created_at ASC",
            )
            .bind(mother_id)
            .fetch_all(&mut *tx)
            .await?;

            if !resumable.is_empty() {
                for row in resumable {
                    let run_id: String = row.get("id");
                    sqlx::query(
                        "UPDATE workspace_runs SET status = 'queued', run_mode = ?, error_code = NULL, error_msg = NULL, updated_at = ? WHERE id = ?",
                    )
                    .bind(run_mode)
                    .bind(&now)
                    .bind(&run_id)
                    .execute(&mut *tx)
                    .await?;
                    created_or_requeued.push(run_id);
                }
                continue;
            }

            // 否则创建一条新的母号根任务（发现空间后若存在多个 Owner 空间会自动拆分出兄弟 run）
            let run_id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO workspace_runs (id, mother_id, target_count, run_mode, step, status, created_at, updated_at) VALUES (?, ?, ?, ?, 'pending', 'queued', ?, ?)",
            )
            .bind(&run_id)
            .bind(mother_id)
            .bind(default_seats)
            .bind(run_mode)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            created_or_requeued.push(run_id);
        }

        tx.commit().await?;
        Ok(created_or_requeued)
    }

    /// 获取所有尚未跑完（pending/failed/partial/discovered/skipped）的母号 ID。
    pub async fn list_pending_mother_ids(&self) -> AppResult<Vec<String>> {
        let rows = sqlx::query(
            "SELECT id FROM mother_accounts WHERE status IN ('pending', 'failed', 'partial', 'discovered', 'skipped') ORDER BY created_at ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|r| r.get("id")).collect())
    }

    /// 原子性地从空闲子号池中为指定 run 分配最多 `target_count` 个子号（先认领空间内已存在的我方子号邮箱，再从 idle 池按顺序抽号）。
    pub async fn allocate_children_for_run(
        &self,
        run_id: &str,
        target_count: usize,
        existing_workspace_emails: &[String],
    ) -> AppResult<Vec<WorkspaceRunChildView>> {
        let _guard = self.alloc_lock.lock().await;
        let mut tx = self.pool.begin().await?;
        let now = now_iso();

        // 1. 读取当前 run 历史全部关联子号（包含 replaced，防止撞 UNIQUE(run_id, child_id)）
        let all_run_children = sqlx::query(
            "SELECT child_id, ordinal, status FROM workspace_run_children WHERE run_id = ? ORDER BY ordinal ASC",
        )
        .bind(run_id)
        .fetch_all(&mut *tx)
        .await?;

        let mut all_seen_in_run: HashSet<String> = HashSet::new();
        let mut active_bound_count = 0usize;
        let mut max_ordinal = 0i64;
        for r in &all_run_children {
            let cid: String = r.get("child_id");
            let ord: i64 = r.get("ordinal");
            let st: String = r.get("status");
            all_seen_in_run.insert(cid);
            if ord > max_ordinal {
                max_ordinal = ord;
            }
            if st != "replaced" {
                active_bound_count += 1;
            }
        }
        let mut next_ordinal = max_ordinal + 1;
        let mut current_count = active_bound_count;

        // 2. 断点续跑认领：若该空间里已有我们子号库里的邮箱（待接受邀请或已入群），优先认领入本 run
        for raw_email in existing_workspace_emails {
            if current_count >= target_count {
                break;
            }
            let email = raw_email.trim().to_ascii_lowercase();
            let candidate = sqlx::query(
                "SELECT id FROM child_accounts WHERE email = ? AND pool_status IN ('idle', 'assigned')",
            )
            .bind(&email)
            .fetch_optional(&mut *tx)
            .await?;

            if let Some(row) = candidate {
                let child_id: String = row.get("id");
                if all_seen_in_run.contains(&child_id) {
                    continue;
                }
                // 确保该子号没有被别的活跃 run 占用
                let occupied_elsewhere: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM workspace_run_children WHERE child_id = ? AND run_id != ? AND status != 'replaced'",
                )
                .bind(&child_id)
                .bind(run_id)
                .fetch_one(&mut *tx)
                .await?;
                if occupied_elsewhere > 0 {
                    continue;
                }

                sqlx::query(
                    "UPDATE child_accounts SET pool_status = 'assigned', updated_at = ? WHERE id = ?",
                )
                .bind(&now)
                .bind(&child_id)
                .execute(&mut *tx)
                .await?;

                sqlx::query(
                    "INSERT INTO workspace_run_children (id, run_id, child_id, ordinal, step, status, role, created_at, updated_at) VALUES (?, ?, ?, ?, 'assigned', 'pending', 'unknown', ?, ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(run_id)
                .bind(&child_id)
                .bind(next_ordinal)
                .bind(&now)
                .bind(&now)
                .execute(&mut *tx)
                .await?;

                all_seen_in_run.insert(child_id);
                next_ordinal += 1;
                current_count += 1;
            }
        }

        // 3. 剩余名额从全局 idle 子号池按导入顺序原子锁定（排除本 run 历史已绑定/已替换的子号，且校验 rows_affected）
        if current_count < target_count {
            let need = (target_count - current_count) as i64;
            let idle_rows = sqlx::query(
                r#"
                SELECT id FROM child_accounts
                WHERE pool_status = 'idle'
                  AND id NOT IN (SELECT child_id FROM workspace_run_children WHERE run_id = ?)
                ORDER BY created_at ASC
                LIMIT ?
                "#,
            )
            .bind(run_id)
            .bind(need)
            .fetch_all(&mut *tx)
            .await?;

            for row in idle_rows {
                let child_id: String = row.get("id");
                if all_seen_in_run.contains(&child_id) {
                    continue;
                }
                let claimed = sqlx::query(
                    "UPDATE child_accounts SET pool_status = 'assigned', updated_at = ? WHERE id = ? AND pool_status = 'idle'",
                )
                .bind(&now)
                .bind(&child_id)
                .execute(&mut *tx)
                .await?;
                if claimed.rows_affected() != 1 {
                    continue;
                }

                sqlx::query(
                    "INSERT INTO workspace_run_children (id, run_id, child_id, ordinal, step, status, role, created_at, updated_at) VALUES (?, ?, ?, ?, 'assigned', 'pending', 'unknown', ?, ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(run_id)
                .bind(&child_id)
                .bind(next_ordinal)
                .bind(&now)
                .bind(&now)
                .execute(&mut *tx)
                .await?;

                all_seen_in_run.insert(child_id);
                next_ordinal += 1;
            }
        }

        tx.commit().await?;
        self.list_run_children(run_id).await
    }

    /// 将 run 内一个失败子号替换为池中下一个空闲子号。
    pub async fn replace_failed_child(
        &self,
        run_id: &str,
        failed_child_id: &str,
    ) -> AppResult<WorkspaceRunChildView> {
        let _guard = self.alloc_lock.lock().await;
        let mut tx = self.pool.begin().await?;
        let now = now_iso();

        let current = sqlx::query(
            "SELECT id, ordinal, step, status FROM workspace_run_children WHERE run_id = ? AND child_id = ? AND status != 'replaced'",
        )
        .bind(run_id)
        .bind(failed_child_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::not_found("run_child_not_found", "该任务下未找到此子号"))?;

        let step: String = current.get("step");
        if step == "owner" {
            return Err(AppError::conflict(
                "already_owner",
                "该子号已是所有者，无需替换",
            ));
        }

        let next_idle = sqlx::query(
            r#"
            SELECT id, email, has_totp, has_pickup_url FROM child_accounts
            WHERE pool_status = 'idle'
              AND id NOT IN (SELECT child_id FROM workspace_run_children WHERE run_id = ?)
            ORDER BY created_at ASC
            LIMIT 1
            "#,
        )
        .bind(run_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::conflict("no_idle_child", "空闲子号池已空，请先导入新子号"))?;

        let new_child_id: String = next_idle.get("id");
        let new_email: String = next_idle.get("email");
        let new_has_totp = next_idle.get::<i64, _>("has_totp") != 0;
        let new_has_pickup_url = next_idle.get::<i64, _>("has_pickup_url") != 0;
        let ordinal: i64 = current.get("ordinal");

        // 标记旧绑定为 replaced，并把旧子号标为 invalid
        sqlx::query(
            "UPDATE workspace_run_children SET status = 'replaced', active_proxy_tag = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(&now)
        .bind(current.get::<String, _>("id"))
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "UPDATE child_accounts SET pool_status = 'invalid', updated_at = ? WHERE id = ? AND pool_status != 'owner'",
        )
        .bind(&now)
        .bind(failed_child_id)
        .execute(&mut *tx)
        .await?;

        // 锁定新子号并插入替换记录
        sqlx::query(
            "UPDATE child_accounts SET pool_status = 'assigned', updated_at = ? WHERE id = ?",
        )
        .bind(&now)
        .bind(&new_child_id)
        .execute(&mut *tx)
        .await?;

        let new_rc_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO workspace_run_children (id, run_id, child_id, ordinal, step, status, role, created_at, updated_at) VALUES (?, ?, ?, ?, 'assigned', 'pending', 'unknown', ?, ?)",
        )
        .bind(&new_rc_id)
        .bind(run_id)
        .bind(&new_child_id)
        .bind(ordinal)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(WorkspaceRunChildView {
            id: new_rc_id,
            run_id: run_id.to_string(),
            child_id: new_child_id,
            email: new_email,
            has_totp: new_has_totp,
            has_pickup_url: new_has_pickup_url,
            ordinal,
            step: "assigned".into(),
            status: "pending".into(),
            platform_member_id: None,
            role: "unknown".into(),
            active_proxy_tag: None,
            error_code: None,
            error_msg: None,
            sub2_status: "none".into(),
            sub2_step: "idle".into(),
            has_sub2_json: false,
            sub2_workspace_id: None,
            sub2_expires_at: None,
            sub2_updated_at: None,
            sub2_error: None,
            sub2_error_code: None,
            sub2_pushed_at: None,
            updated_at: now,
        })
    }

    pub async fn list_run_children(&self, run_id: &str) -> AppResult<Vec<WorkspaceRunChildView>> {
        let rows = sqlx::query(
            r#"
            SELECT
                rc.id, rc.run_id, rc.child_id, c.email, c.has_totp, c.has_pickup_url, rc.ordinal,
                rc.step, rc.status, rc.platform_member_id, rc.role, rc.active_proxy_tag,
                rc.error_code, rc.error_msg, rc.updated_at,
                c.sub2_status, c.sub2_step, c.sub2_json_enc, c.sub2_workspace_id,
                c.sub2_expires_at, c.sub2_updated_at, c.sub2_error, c.sub2_error_code, c.sub2_pushed_at
            FROM workspace_run_children rc
            JOIN child_accounts c ON c.id = rc.child_id
            WHERE rc.run_id = ? AND rc.status != 'replaced'
            ORDER BY rc.ordinal ASC
            "#,
        )
        .bind(run_id)
        .fetch_all(&self.pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| {
                let sub2_enc: Option<String> = r.get("sub2_json_enc");
                WorkspaceRunChildView {
                    id: r.get("id"),
                    run_id: r.get("run_id"),
                    child_id: r.get("child_id"),
                    email: r.get("email"),
                    has_totp: r.get::<i64, _>("has_totp") != 0,
                    has_pickup_url: r.get::<i64, _>("has_pickup_url") != 0,
                    ordinal: r.get("ordinal"),
                    step: r.get("step"),
                    status: r.get("status"),
                    platform_member_id: r.get("platform_member_id"),
                    role: r.get("role"),
                    active_proxy_tag: r.get("active_proxy_tag"),
                    error_code: r.get("error_code"),
                    error_msg: r.get("error_msg"),
                    sub2_status: r.get("sub2_status"),
                    sub2_step: r.get("sub2_step"),
                    has_sub2_json: sub2_enc.as_deref().is_some_and(|s| !s.is_empty()),
                    sub2_workspace_id: r.get("sub2_workspace_id"),
                    sub2_expires_at: r.get("sub2_expires_at"),
                    sub2_updated_at: r.get("sub2_updated_at"),
                    sub2_error: r.get("sub2_error"),
                    sub2_error_code: r.get("sub2_error_code"),
                    sub2_pushed_at: r.get("sub2_pushed_at"),
                    updated_at: r.get("updated_at"),
                }
            })
            .collect())
    }

    /// 当用户在空间成员面板移除某位成员（或撤回其暂缓邀请）时，若该邮箱对应我方已追踪子号，则同步清理其绑定状态。
    pub async fn mark_run_child_removed_by_email(&self, run_id: &str, email: &str) -> AppResult<()> {
        let now = now_iso();
        let needle = email.trim().to_ascii_lowercase();
        let child_id: Option<String> = sqlx::query_scalar(
            r#"
            SELECT rc.child_id
            FROM workspace_run_children rc
            JOIN child_accounts c ON c.id = rc.child_id
            WHERE rc.run_id = ? AND lower(c.email) = ? AND rc.status != 'replaced'
            LIMIT 1
            "#,
        )
        .bind(run_id)
        .bind(&needle)
        .fetch_optional(&self.pool)
        .await?;

        if let Some(cid) = child_id {
            sqlx::query(
                "UPDATE workspace_run_children SET status = 'replaced', error_code = 'member_removed', error_msg = '已从空间手动移除', updated_at = ? WHERE run_id = ? AND child_id = ?",
            )
            .bind(&now)
            .bind(run_id)
            .bind(&cid)
            .execute(&self.pool)
            .await?;

            sqlx::query(
                "UPDATE child_accounts SET pool_status = 'idle', updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(&cid)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    /// 当用户在空间成员面板手动修改某位成员的角色（所有者/管理员/普通成员）时，若该邮箱属于我方追踪子号，同步刷新其子号进度与汇总池状态。
    pub async fn sync_run_child_role_by_email(
        &self,
        run_id: &str,
        email: &str,
        normalized_role: &str,
    ) -> AppResult<()> {
        let now = now_iso();
        let needle = email.trim().to_ascii_lowercase();
        let child_id: Option<String> = sqlx::query_scalar(
            r#"
            SELECT rc.child_id
            FROM workspace_run_children rc
            JOIN child_accounts c ON c.id = rc.child_id
            WHERE rc.run_id = ? AND lower(c.email) = ? AND rc.status != 'replaced'
            LIMIT 1
            "#,
        )
        .bind(run_id)
        .bind(&needle)
        .fetch_optional(&self.pool)
        .await?;

        if let Some(cid) = child_id {
            let (next_step, next_status, next_pool) = if normalized_role == "owner" {
                ("owner", "succeeded", "owner")
            } else {
                ("joined", "pending", "assigned")
            };
            sqlx::query(
                r#"
                UPDATE workspace_run_children
                SET step = ?, status = ?, role = ?, error_code = NULL, error_msg = NULL, updated_at = ?
                WHERE run_id = ? AND child_id = ? AND status != 'replaced'
                "#,
            )
            .bind(next_step)
            .bind(next_status)
            .bind(normalized_role)
            .bind(&now)
            .bind(run_id)
            .bind(&cid)
            .execute(&self.pool)
            .await?;

            sqlx::query(
                "UPDATE child_accounts SET pool_status = ?, updated_at = ? WHERE id = ?",
            )
            .bind(next_pool)
            .bind(&now)
            .bind(&cid)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    pub async fn update_run_child(
        &self,
        run_id: &str,
        child_id: &str,
        step: &str,
        status: &str,
        platform_member_id: Option<&str>,
        role: Option<&str>,
        active_proxy_tag: Option<&str>,
        error_code: Option<&str>,
        error_msg: Option<&str>,
    ) -> AppResult<()> {
        let now = now_iso();
        sqlx::query(
            r#"
            UPDATE workspace_run_children
            SET step = ?, status = ?,
                platform_member_id = COALESCE(?, platform_member_id),
                role = COALESCE(?, role),
                active_proxy_tag = ?,
                error_code = ?, error_msg = ?, updated_at = ?
            WHERE run_id = ? AND child_id = ? AND status != 'replaced'
            "#,
        )
        .bind(step)
        .bind(status)
        .bind(platform_member_id)
        .bind(role)
        .bind(active_proxy_tag)
        .bind(error_code)
        .bind(error_msg)
        .bind(&now)
        .bind(run_id)
        .bind(child_id)
        .execute(&self.pool)
        .await?;

        if step == "owner" && status == "succeeded" {
            self.update_child_pool_status(child_id, "owner").await?;
        }
        Ok(())
    }

    pub async fn update_run_progress(
        &self,
        run_id: &str,
        step: &str,
        status: &str,
        active_proxy_tag: Option<&str>,
        error_code: Option<&str>,
        error_msg: Option<&str>,
        mark_finished: bool,
    ) -> AppResult<()> {
        let now = now_iso();
        let finished_at = if mark_finished { Some(now.clone()) } else { None };
        sqlx::query(
            r#"
            UPDATE workspace_runs
            SET step = ?, status = ?, active_proxy_tag = ?,
                error_code = ?, error_msg = ?,
                started_at = COALESCE(started_at, ?),
                finished_at = COALESCE(?, finished_at),
                updated_at = ?
            WHERE id = ?
            "#,
        )
        .bind(step)
        .bind(status)
        .bind(active_proxy_tag)
        .bind(error_code)
        .bind(error_msg)
        .bind(&now)
        .bind(&finished_at)
        .bind(&now)
        .bind(run_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update_run_workspace_info(
        &self,
        run_id: &str,
        platform_workspace_id: &str,
        workspace_name: &str,
        mother_role: &str,
        seat_limit: Option<i64>,
        seat_used: Option<i64>,
        target_count: i64,
    ) -> AppResult<()> {
        sqlx::query(
            r#"
            UPDATE workspace_runs
            SET platform_workspace_id = ?, workspace_name = ?, mother_role = ?,
                seat_limit = ?, seat_used = ?, target_count = ?, updated_at = ?
            WHERE id = ?
            "#,
        )
        .bind(platform_workspace_id)
        .bind(workspace_name)
        .bind(mother_role)
        .bind(seat_limit)
        .bind(seat_used)
        .bind(target_count)
        .bind(now_iso())
        .bind(run_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 持久化完整空间成员与席位快照 JSON，使已发现空间的母号无需重新同步即可直接查看全部空间信息。
    pub async fn save_run_snapshot(
        &self,
        run_id: &str,
        snapshot: &WorkspaceSnapshotCache,
    ) -> AppResult<()> {
        let json = serde_json::to_string(snapshot).map_err(|e| AppError::internal(e.to_string()))?;
        sqlx::query("UPDATE workspace_runs SET snapshot_json = ?, updated_at = ? WHERE id = ?")
            .bind(&json)
            .bind(now_iso())
            .bind(run_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 将空间专属操作凭据（Bearer Token + Cookies）AES-256-GCM 加密持久化至 SQLite，跨重启直接复用免反复换 Token。
    pub async fn save_run_workspace_access(
        &self,
        run_id: &str,
        access: &crate::protocol::workspace::WorkspaceAccess,
    ) -> AppResult<()> {
        let json = serde_json::to_string(access).map_err(|e| AppError::internal(e.to_string()))?;
        let enc = self.vault.seal(&json).map_err(AppError::internal)?;
        sqlx::query(
            "UPDATE workspace_runs SET workspace_access_enc = ?, updated_at = ? WHERE id = ?",
        )
        .bind(&enc)
        .bind(now_iso())
        .bind(run_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 读取指定空间已持久化的未过期 WorkspaceAccess（要求距过期仍剩至少 2 分钟）。
    pub async fn get_run_workspace_access(
        &self,
        run_id: &str,
        expected_workspace_id: &str,
    ) -> AppResult<Option<crate::protocol::workspace::WorkspaceAccess>> {
        let enc: Option<String> = sqlx::query_scalar(
            "SELECT workspace_access_enc FROM workspace_runs WHERE id = ?",
        )
        .bind(run_id)
        .fetch_optional(&self.pool)
        .await?
        .flatten();
        let Some(enc) = enc.filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let plain = match self.vault.open(&enc) {
            Ok(p) => p,
            Err(_) => return Ok(None),
        };
        let access: crate::protocol::workspace::WorkspaceAccess =
            match serde_json::from_str(&plain) {
                Ok(a) => a,
                Err(_) => return Ok(None),
            };
        if access.workspace_id != expected_workspace_id {
            return Ok(None);
        }
        if access.expires_at > Utc::now() + chrono::Duration::minutes(2) {
            return Ok(Some(access));
        }
        Ok(None)
    }

    /// 清空指定空间（或母号名下所有空间）已缓存的 WorkspaceAccess（当收到 HTTP 401 或清除母号会话时调用）。
    pub async fn clear_run_workspace_access(&self, run_id: &str) -> AppResult<()> {
        sqlx::query(
            "UPDATE workspace_runs SET workspace_access_enc = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(now_iso())
        .bind(run_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn clear_mother_workspace_accesses(&self, mother_id: &str) -> AppResult<()> {
        sqlx::query(
            "UPDATE workspace_runs SET workspace_access_enc = NULL, updated_at = ? WHERE mother_id = ?",
        )
        .bind(now_iso())
        .bind(mother_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 当单个母号发现多个可管理空间时，为第 2 个及以后的空间创建独立流水线记录，并自动归入父任务所属活跃批次。
    #[allow(clippy::too_many_arguments)]
    pub async fn create_sibling_workspace_run(
        &self,
        parent_run_id: &str,
        mother_id: &str,
        platform_workspace_id: &str,
        workspace_name: &str,
        mother_role: &str,
        target_count: i64,
        seat_mode: &str,
        run_mode: &str,
    ) -> AppResult<String> {
        let now = now_iso();
        // 若该母号+空间已存在记录则复用并刷新模式与席位策略
        let sibling_id = if let Some(existing) = sqlx::query_scalar::<_, String>(
            "SELECT id FROM workspace_runs WHERE mother_id = ? AND platform_workspace_id = ? LIMIT 1",
        )
        .bind(mother_id)
        .bind(platform_workspace_id)
        .fetch_optional(&self.pool)
        .await?
        {
            sqlx::query(
                "UPDATE workspace_runs SET run_mode = ?, seat_mode = ?, target_count = ?, updated_at = ? WHERE id = ? AND status NOT IN ('running', 'queued')",
            )
            .bind(run_mode)
            .bind(seat_mode)
            .bind(target_count)
            .bind(&now)
            .bind(&existing)
            .execute(&self.pool)
            .await?;
            existing
        } else {
            let id = Uuid::new_v4().to_string();
            sqlx::query(
                r#"
                INSERT INTO workspace_runs (
                    id, mother_id, platform_workspace_id, workspace_name, mother_role,
                    target_count, seat_mode, run_mode, step, status, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'discover', 'queued', ?, ?)
                "#,
            )
            .bind(&id)
            .bind(mother_id)
            .bind(platform_workspace_id)
            .bind(workspace_name)
            .bind(mother_role)
            .bind(target_count)
            .bind(seat_mode)
            .bind(run_mode)
            .bind(&now)
            .bind(&now)
            .execute(&self.pool)
            .await?;
            id
        };

        // 同步挂载到父任务所在的所有运行中批次，确保 Studio 实时显示该母号的多空间
        let active_batches: Vec<String> = sqlx::query_scalar(
            r#"
            SELECT DISTINCT b.id
            FROM batch_tasks b
            JOIN batch_task_items i ON i.batch_id = b.id
            WHERE i.run_id = ? AND b.status = 'running'
            "#,
        )
        .bind(parent_run_id)
        .fetch_all(&self.pool)
        .await?;

        for batch_id in active_batches {
            let next_ord: i64 = sqlx::query_scalar(
                "SELECT COALESCE(MAX(ordinal), 0) + 1 FROM batch_task_items WHERE batch_id = ?",
            )
            .bind(&batch_id)
            .fetch_one(&self.pool)
            .await?;
            let inserted = sqlx::query(
                "INSERT OR IGNORE INTO batch_task_items (id, batch_id, mother_id, run_id, ordinal, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(&batch_id)
            .bind(mother_id)
            .bind(&sibling_id)
            .bind(next_ord)
            .bind(&now)
            .execute(&self.pool)
            .await?;
            if inserted.rows_affected() > 0 {
                sqlx::query(
                    "UPDATE batch_tasks SET total_count = (SELECT COUNT(*) FROM batch_task_items WHERE batch_id = ?), updated_at = ? WHERE id = ?",
                )
                .bind(&batch_id)
                .bind(&now)
                .bind(&batch_id)
                .execute(&self.pool)
                .await?;
            }
        }

        Ok(sibling_id)
    }

    /// 将指定 run 的执行模式升级为 `full`（用于「仅已发现空间」后点击「继续跑完整流程」）。
    pub async fn set_run_mode(&self, run_id: &str, run_mode: &str) -> AppResult<()> {
        sqlx::query("UPDATE workspace_runs SET run_mode = ?, updated_at = ? WHERE id = ?")
            .bind(run_mode)
            .bind(now_iso())
            .bind(run_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 轻量查询单个母号名下全部空间 run 摘要（避免全表扫与 LIMIT 截断）。
    pub async fn list_mother_run_summaries(
        &self,
        mother_id: &str,
    ) -> AppResult<Vec<(String, String, Option<String>, Option<String>)>> {
        let rows = sqlx::query(
            "SELECT status, step, error_code, error_msg FROM workspace_runs WHERE mother_id = ? ORDER BY updated_at DESC",
        )
        .bind(mother_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    r.get("status"),
                    r.get("step"),
                    r.get("error_code"),
                    r.get("error_msg"),
                )
            })
            .collect())
    }

    pub async fn get_run_view(&self, run_id: &str) -> AppResult<WorkspaceRunView> {
        let mut runs = self.list_runs_internal(Some(run_id), None, None).await?;
        runs.pop()
            .ok_or_else(|| AppError::not_found("run_not_found", "流水线任务不存在"))
    }

    pub async fn list_runs(
        &self,
        status_filter: Option<&str>,
        search: Option<&str>,
    ) -> AppResult<Vec<WorkspaceRunView>> {
        self.list_runs_internal(None, status_filter, search).await
    }

    async fn list_runs_internal(
        &self,
        only_run_id: Option<&str>,
        status_filter: Option<&str>,
        search: Option<&str>,
    ) -> AppResult<Vec<WorkspaceRunView>> {
        let rows = if let Some(run_id) = only_run_id {
            sqlx::query(
                r#"
                SELECT r.*, m.email AS mother_email
                FROM workspace_runs r
                JOIN mother_accounts m ON m.id = r.mother_id
                WHERE r.id = ?
                "#,
            )
            .bind(run_id)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT r.*, m.email AS mother_email
                FROM workspace_runs r
                JOIN mother_accounts m ON m.id = r.mother_id
                ORDER BY
                    CASE r.status
                        WHEN 'running' THEN 0
                        WHEN 'queued' THEN 1
                        WHEN 'partial' THEN 2
                        WHEN 'failed' THEN 3
                        WHEN 'paused' THEN 4
                        WHEN 'discovered' THEN 5
                        WHEN 'completed' THEN 6
                        ELSE 7
                    END,
                    r.updated_at DESC
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        };

        let child_rows = sqlx::query(
            r#"
            SELECT
                rc.id, rc.run_id, rc.child_id, c.email, c.has_totp, c.has_pickup_url, rc.ordinal,
                rc.step, rc.status, rc.platform_member_id, rc.role, rc.active_proxy_tag,
                rc.error_code, rc.error_msg, rc.updated_at,
                c.sub2_status, c.sub2_step, c.sub2_json_enc, c.sub2_workspace_id,
                c.sub2_expires_at, c.sub2_updated_at, c.sub2_error, c.sub2_error_code, c.sub2_pushed_at
            FROM workspace_run_children rc
            JOIN child_accounts c ON c.id = rc.child_id
            WHERE rc.status != 'replaced'
            ORDER BY rc.ordinal ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut children_by_run: HashMap<String, Vec<WorkspaceRunChildView>> = HashMap::new();
        for cr in child_rows {
            let run_id: String = cr.get("run_id");
            let sub2_enc: Option<String> = cr.get("sub2_json_enc");
            children_by_run.entry(run_id.clone()).or_default().push(
                WorkspaceRunChildView {
                    id: cr.get("id"),
                    run_id,
                    child_id: cr.get("child_id"),
                    email: cr.get("email"),
                    has_totp: cr.get::<i64, _>("has_totp") != 0,
                    has_pickup_url: cr.get::<i64, _>("has_pickup_url") != 0,
                    ordinal: cr.get("ordinal"),
                    step: cr.get("step"),
                    status: cr.get("status"),
                    platform_member_id: cr.get("platform_member_id"),
                    role: cr.get("role"),
                    active_proxy_tag: cr.get("active_proxy_tag"),
                    error_code: cr.get("error_code"),
                    error_msg: cr.get("error_msg"),
                    sub2_status: cr.get("sub2_status"),
                    sub2_step: cr.get("sub2_step"),
                    has_sub2_json: sub2_enc.as_deref().is_some_and(|s| !s.is_empty()),
                    sub2_workspace_id: cr.get("sub2_workspace_id"),
                    sub2_expires_at: cr.get("sub2_expires_at"),
                    sub2_updated_at: cr.get("sub2_updated_at"),
                    sub2_error: cr.get("sub2_error"),
                    sub2_error_code: cr.get("sub2_error_code"),
                    sub2_pushed_at: cr.get("sub2_pushed_at"),
                    updated_at: cr.get("updated_at"),
                },
            );
        }

        let search_lc = search.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
        let status_opt = status_filter.map(str::trim).filter(|s| !s.is_empty());

        let mut result = Vec::with_capacity(rows.len());
        for r in rows {
            let id: String = r.get("id");
            let mother_email: String = r.get("mother_email");
            let workspace_name: Option<String> = r.get("workspace_name");
            let status: String = r.get("status");
            let children = children_by_run.remove(&id).unwrap_or_default();

            if let Some(st) = status_opt {
                if status != st {
                    continue;
                }
            }
            if let Some(ref q) = search_lc {
                let matched_mother = mother_email.contains(q);
                let matched_ws = workspace_name
                    .as_deref()
                    .is_some_and(|w| w.to_ascii_lowercase().contains(q));
                let matched_child = children.iter().any(|c| c.email.contains(q));
                if !matched_mother && !matched_ws && !matched_child {
                    continue;
                }
            }

            let invited_count = children
                .iter()
                .filter(|c| matches!(c.step.as_str(), "invited" | "accepting" | "joined" | "owner"))
                .count();
            let joined_count = children
                .iter()
                .filter(|c| matches!(c.step.as_str(), "joined" | "owner"))
                .count();
            let owner_count = children.iter().filter(|c| c.step == "owner").count();
            let failed_count = children.iter().filter(|c| c.status == "failed").count();
            let snapshot: Option<WorkspaceSnapshotCache> = r
                .get::<Option<String>, _>("snapshot_json")
                .and_then(|raw| serde_json::from_str(&raw).ok());

            result.push(WorkspaceRunView {
                id,
                mother_id: r.get("mother_id"),
                mother_email,
                platform_workspace_id: r.get("platform_workspace_id"),
                workspace_name,
                mother_role: r.get("mother_role"),
                seat_limit: r.get("seat_limit"),
                seat_used: r.get("seat_used"),
                target_count: r.get("target_count"),
                seat_mode: r.get("seat_mode"),
                run_mode: r.get("run_mode"),
                auto_sub2: r.get::<i64, _>("auto_sub2") != 0,
                step: r.get("step"),
                status,
                active_proxy_tag: r.get("active_proxy_tag"),
                error_code: r.get("error_code"),
                error_msg: r.get("error_msg"),
                started_at: r.get("started_at"),
                finished_at: r.get("finished_at"),
                updated_at: r.get("updated_at"),
                invited_count,
                joined_count,
                owner_count,
                failed_count,
                snapshot,
                children,
            });
        }

        Ok(result)
    }

    pub async fn dashboard_stats(
        &self,
        paused: bool,
        proxy_mode: String,
        active_proxy_count: usize,
    ) -> AppResult<DashboardStats> {
        let total_mothers: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM mother_accounts")
                .fetch_one(&self.pool)
                .await?;
        let pending_mothers: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM mother_accounts WHERE status IN ('pending', 'discovered')",
        )
        .fetch_one(&self.pool)
        .await?;
        let running_runs: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM workspace_runs WHERE status IN ('running', 'queued')",
        )
        .fetch_one(&self.pool)
        .await?;
        let completed_runs: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM workspace_runs WHERE status = 'completed'",
        )
        .fetch_one(&self.pool)
        .await?;
        let attention_runs: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM workspace_runs WHERE status IN ('failed', 'partial', 'skipped')",
        )
        .fetch_one(&self.pool)
        .await?;
        let idle_children: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM child_accounts WHERE pool_status = 'idle'",
        )
        .fetch_one(&self.pool)
        .await?;
        let owner_children: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM child_accounts WHERE pool_status = 'owner'",
        )
        .fetch_one(&self.pool)
        .await?;
        let total_children: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM child_accounts")
                .fetch_one(&self.pool)
                .await?;
        let sub2_ready_children: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM child_accounts WHERE sub2_json_enc IS NOT NULL AND sub2_json_enc != ''",
        )
        .fetch_one(&self.pool)
        .await?;
        let sub2_expiring_children = self
            .list_expiring_sub2_child_ids(48)
            .await
            .map(|v| v.len() as i64)
            .unwrap_or(0);
        let health_warn_children: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM child_accounts WHERE health_status IN ('dropped_free', 'banned', 'phone_required', 'invalid_cred')",
        )
        .fetch_one(&self.pool)
        .await?;

        // 统计订阅异常或 3 天内临期/已过期的母号数
        let snap_rows = sqlx::query(
            "SELECT mother_id, snapshot_json FROM workspace_runs WHERE snapshot_json IS NOT NULL AND snapshot_json != ''",
        )
        .fetch_all(&self.pool)
        .await?;
        let mother_cutoff = Utc::now() + chrono::Duration::days(3);
        let mut expiring_mother_set: HashSet<String> = HashSet::new();
        for sr in snap_rows {
            let mid: String = sr.get("mother_id");
            let raw: String = sr.get("snapshot_json");
            if let Ok(snap) = serde_json::from_str::<WorkspaceSnapshotCache>(&raw) {
                let expired_or_soon = !snap.subscription_active
                    || snap
                        .active_until
                        .as_deref()
                        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                        .is_some_and(|dt| dt.with_timezone(&Utc) <= mother_cutoff);
                if expired_or_soon {
                    expiring_mother_set.insert(mid);
                }
            }
        }
        let expiring_mothers = expiring_mother_set.len() as i64;

        Ok(DashboardStats {
            total_mothers,
            pending_mothers,
            running_runs,
            completed_runs,
            attention_runs,
            idle_children,
            owner_children,
            total_children,
            sub2_ready_children,
            sub2_expiring_children,
            health_warn_children,
            expiring_mothers,
            paused,
            proxy_mode,
            active_proxy_count,
        })
    }

    // ==================== Structured Logs ====================

    #[allow(clippy::too_many_arguments)]
    pub async fn append_log(
        &self,
        run_id: Option<&str>,
        mother_id: Option<&str>,
        mother_email: Option<String>,
        child_id: Option<&str>,
        child_email: Option<String>,
        scope: &str,
        stage: &str,
        level: &str,
        proxy_tag: Option<&str>,
        http_status: Option<i64>,
        duration_ms: Option<i64>,
        diagnostic_code: Option<&str>,
        message: impl Into<String>,
    ) -> AppResult<ExecutionLogView> {
        let now = now_iso();
        let message = message.into();
        let res = sqlx::query(
            r#"
            INSERT INTO execution_logs (
                run_id, mother_id, child_id, scope, stage, level,
                proxy_tag, http_status, duration_ms, diagnostic_code, message, created_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(run_id)
        .bind(mother_id)
        .bind(child_id)
        .bind(scope)
        .bind(stage)
        .bind(level)
        .bind(proxy_tag)
        .bind(http_status)
        .bind(duration_ms)
        .bind(diagnostic_code)
        .bind(&message)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        Ok(ExecutionLogView {
            id: res.last_insert_rowid(),
            run_id: run_id.map(str::to_string),
            mother_id: mother_id.map(str::to_string),
            mother_email,
            child_id: child_id.map(str::to_string),
            child_email,
            scope: scope.to_string(),
            stage: stage.to_string(),
            level: level.to_string(),
            proxy_tag: proxy_tag.map(str::to_string),
            http_status,
            duration_ms,
            diagnostic_code: diagnostic_code.map(str::to_string),
            message,
            created_at: now,
        })
    }

    pub async fn list_logs(
        &self,
        run_id: Option<&str>,
        mother_id: Option<&str>,
        child_id: Option<&str>,
        level: Option<&str>,
        stage: Option<&str>,
        limit: i64,
    ) -> AppResult<Vec<ExecutionLogView>> {
        let limit = limit.clamp(1, 1000);
        let rows = sqlx::query(
            r#"
            SELECT
                l.id, l.run_id, l.mother_id, m.email AS mother_email,
                l.child_id, c.email AS child_email, l.scope, l.stage, l.level,
                l.proxy_tag, l.http_status, l.duration_ms, l.diagnostic_code,
                l.message, l.created_at
            FROM execution_logs l
            LEFT JOIN mother_accounts m ON m.id = l.mother_id
            LEFT JOIN child_accounts c ON c.id = l.child_id
            WHERE (? IS NULL OR l.run_id = ?)
              AND (? IS NULL OR l.mother_id = ?)
              AND (? IS NULL OR l.child_id = ?)
              AND (? IS NULL OR l.level = ?)
              AND (? IS NULL OR l.stage = ?)
            ORDER BY l.id DESC
            LIMIT ?
            "#,
        )
        .bind(run_id)
        .bind(run_id)
        .bind(mother_id)
        .bind(mother_id)
        .bind(child_id)
        .bind(child_id)
        .bind(level)
        .bind(level)
        .bind(stage)
        .bind(stage)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| ExecutionLogView {
                id: r.get("id"),
                run_id: r.get("run_id"),
                mother_id: r.get("mother_id"),
                mother_email: r.get("mother_email"),
                child_id: r.get("child_id"),
                child_email: r.get("child_email"),
                scope: r.get("scope"),
                stage: r.get("stage"),
                level: r.get("level"),
                proxy_tag: r.get("proxy_tag"),
                http_status: r.get("http_status"),
                duration_ms: r.get("duration_ms"),
                diagnostic_code: r.get("diagnostic_code"),
                message: r.get("message"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// 聚合「实时总览」执行走势图与各母号微型 Sparkline 指标（纯只读查询，基于真实 execution_logs）。
    pub async fn activity_telemetry(
        &self,
        range: &str,
        mother_id: Option<&str>,
    ) -> AppResult<ActivityTelemetryView> {
        let (norm_range, bucket_count, bucket_secs): (&str, usize, i64) = match range {
            "1h" => ("1h", 20, 180),      // 20 × 3 分钟 = 1 小时
            "7d" => ("7d", 28, 21_600),   // 28 × 6 小时 = 7 天
            _ => ("24h", 24, 3_600),      // 24 × 1 小时 = 24 小时
        };
        let total_secs = bucket_secs * (bucket_count as i64);
        let now = Utc::now();
        // 向下对齐到当前分桶边界，确保图表 X 轴整点清爽稳定
        let aligned_end_ts = (now.timestamp() / bucket_secs + 1) * bucket_secs;
        let window_start_ts = aligned_end_ts - total_secs;
        let window_start_iso = DateTime::from_timestamp(window_start_ts, 0)
            .unwrap_or(now)
            .to_rfc3339();

        let rows = sqlx::query(
            r#"
            SELECT mother_id, stage, level, duration_ms, created_at
            FROM execution_logs
            WHERE created_at >= ?
            ORDER BY id ASC
            "#,
        )
        .bind(&window_start_iso)
        .fetch_all(&self.pool)
        .await?;

        let mut bucket_events = vec![0i64; bucket_count];
        let mut bucket_errors = vec![0i64; bucket_count];
        let mut bucket_owners = vec![0i64; bucket_count];
        let mut bucket_lat_sum = vec![0i64; bucket_count];
        let mut bucket_lat_cnt = vec![0i64; bucket_count];

        let mut total_events = 0i64;
        let mut error_events = 0i64;
        let mut owner_events = 0i64;
        let mut total_lat_sum = 0i64;
        let mut total_lat_cnt = 0i64;

        // 每个母号使用 12 个等宽微桶生成行内 Sparkline，且始终返回全局母号数据
        const SPARK_BINS: usize = 12;
        let spark_bin_secs = (total_secs / (SPARK_BINS as i64)).max(1);
        struct MotherAcc {
            events: i64,
            errors: i64,
            lat_sum: i64,
            lat_cnt: i64,
            last_lat: Option<i64>,
            sparkline: [i64; SPARK_BINS],
        }
        let mut mother_acc: HashMap<String, MotherAcc> = HashMap::new();

        for row in rows {
            let row_mother_id: Option<String> = row.get("mother_id");
            let stage: String = row.get("stage");
            let level: String = row.get("level");
            let duration_ms: Option<i64> = row.get("duration_ms");
            let created_at: String = row.get("created_at");

            let Ok(dt) = DateTime::parse_from_rfc3339(&created_at) else {
                continue;
            };
            let ts = dt.timestamp();
            if ts < window_start_ts {
                continue;
            }
            let elapsed = (ts - window_start_ts).max(0);
            let is_err = level == "error";
            let is_owner_stage = stage == "grant_owner" && level == "info";
            let valid_lat = duration_ms.filter(|ms| *ms > 0);

            if let Some(mid) = row_mother_id.as_deref() {
                let s_idx = ((elapsed / spark_bin_secs) as usize).min(SPARK_BINS - 1);
                let acc = mother_acc.entry(mid.to_string()).or_insert_with(|| MotherAcc {
                    events: 0,
                    errors: 0,
                    lat_sum: 0,
                    lat_cnt: 0,
                    last_lat: None,
                    sparkline: [0; SPARK_BINS],
                });
                acc.events += 1;
                if is_err {
                    acc.errors += 1;
                }
                if let Some(ms) = valid_lat {
                    acc.lat_sum += ms;
                    acc.lat_cnt += 1;
                    acc.last_lat = Some(ms);
                }
                acc.sparkline[s_idx] += 1;
            }

            if let Some(filter_mid) = mother_id {
                if row_mother_id.as_deref() != Some(filter_mid) {
                    continue;
                }
            }

            let b_idx = ((elapsed / bucket_secs) as usize).min(bucket_count - 1);
            bucket_events[b_idx] += 1;
            total_events += 1;
            if is_err {
                bucket_errors[b_idx] += 1;
                error_events += 1;
            }
            if is_owner_stage {
                bucket_owners[b_idx] += 1;
                owner_events += 1;
            }
            if let Some(ms) = valid_lat {
                bucket_lat_sum[b_idx] += ms;
                bucket_lat_cnt[b_idx] += 1;
                total_lat_sum += ms;
                total_lat_cnt += 1;
            }
        }

        let buckets = (0..bucket_count)
            .map(|idx| {
                let ts = window_start_ts + (idx as i64) * bucket_secs;
                let start_at = DateTime::from_timestamp(ts, 0)
                    .unwrap_or(now)
                    .to_rfc3339();
                ActivityBucketView {
                    start_at,
                    events: bucket_events[idx],
                    errors: bucket_errors[idx],
                    owner_events: bucket_owners[idx],
                    avg_latency_ms: if bucket_lat_cnt[idx] > 0 {
                        bucket_lat_sum[idx] / bucket_lat_cnt[idx]
                    } else {
                        0
                    },
                }
            })
            .collect();

        let mother_sparklines = mother_acc
            .into_iter()
            .map(|(mid, acc)| {
                (
                    mid,
                    MotherTelemetryBrief {
                        events: acc.events,
                        errors: acc.errors,
                        avg_latency_ms: if acc.lat_cnt > 0 {
                            acc.lat_sum / acc.lat_cnt
                        } else {
                            0
                        },
                        last_latency_ms: acc.last_lat,
                        sparkline: acc.sparkline.to_vec(),
                    },
                )
            })
            .collect();

        Ok(ActivityTelemetryView {
            range: norm_range.to_string(),
            mother_id: mother_id.map(str::to_string),
            total_events,
            error_events,
            owner_events,
            avg_latency_ms: if total_lat_cnt > 0 {
                total_lat_sum / total_lat_cnt
            } else {
                0
            },
            buckets,
            mother_sparklines,
        })
    }

    // ==================== Export Helpers ====================

    /// 导出指定状态的子号明文材料（保留 2FA 与取件 URL）。
    pub async fn export_children_txt(&self, pool_status: Option<&str>) -> AppResult<String> {
        let rows = sqlx::query(
            "SELECT email, password_enc, totp_enc, pickup_url_enc FROM child_accounts WHERE (? IS NULL OR pool_status = ?) ORDER BY created_at ASC",
        )
        .bind(pool_status)
        .bind(pool_status)
        .fetch_all(&self.pool)
        .await?;

        let mut out = String::new();
        for row in rows {
            let email: String = row.get("email");
            let pw = self
                .vault
                .open(&row.get::<String, _>("password_enc"))
                .map_err(AppError::internal)?;
            let totp = open_optional_vault(&self.vault, row.get("totp_enc"))?;
            let pickup = open_optional_vault(&self.vault, row.get("pickup_url_enc"))?;
            out.push_str(&format_account_export_line(
                &email,
                &pw,
                totp.as_deref(),
                pickup.as_deref(),
            ));
        }
        Ok(out)
    }

    /// 导出指定空间流水线下的我方邀请子号明文材料（保留 2FA 与取件 URL）。
    pub async fn export_run_children_txt(&self, run_id: &str) -> AppResult<String> {
        let rows = sqlx::query(
            r#"
            SELECT c.email, c.password_enc, c.totp_enc, c.pickup_url_enc
            FROM workspace_run_children rc
            JOIN child_accounts c ON c.id = rc.child_id
            WHERE rc.run_id = ? AND rc.status != 'replaced'
            ORDER BY rc.ordinal ASC
            "#,
        )
        .bind(run_id)
        .fetch_all(&self.pool)
        .await?;

        let mut out = String::new();
        for row in rows {
            let email: String = row.get("email");
            let pw = self
                .vault
                .open(&row.get::<String, _>("password_enc"))
                .map_err(AppError::internal)?;
            let totp = open_optional_vault(&self.vault, row.get("totp_enc"))?;
            let pickup = open_optional_vault(&self.vault, row.get("pickup_url_enc"))?;
            out.push_str(&format_account_export_line(
                &email,
                &pw,
                totp.as_deref(),
                pickup.as_deref(),
            ));
        }
        Ok(out)
    }

    /// 导出选中母号明文材料（保留 2FA 与取件 URL）。
    pub async fn export_mothers_txt(&self, ids: Option<&[String]>) -> AppResult<String> {
        let rows = sqlx::query(
            "SELECT id, email, password_enc, totp_enc, pickup_url_enc FROM mother_accounts ORDER BY created_at ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        let filter: Option<HashSet<&str>> = ids.map(|list| list.iter().map(String::as_str).collect());

        let mut out = String::new();
        for row in rows {
            let id: String = row.get("id");
            if let Some(ref set) = filter {
                if !set.contains(id.as_str()) {
                    continue;
                }
            }
            let email: String = row.get("email");
            let pw = self
                .vault
                .open(&row.get::<String, _>("password_enc"))
                .map_err(AppError::internal)?;
            let totp = open_optional_vault(&self.vault, row.get("totp_enc"))?;
            let pickup = open_optional_vault(&self.vault, row.get("pickup_url_enc"))?;
            out.push_str(&format_account_export_line(
                &email,
                &pw,
                totp.as_deref(),
                pickup.as_deref(),
            ));
        }
        Ok(out)
    }

    /// 导出按空间汇总明细 CSV（含 BOM，Excel 打开无乱码）。
    pub async fn export_workspace_summary_csv(&self) -> AppResult<String> {
        let runs = self.list_runs(None, None).await?;
        let mut out = String::from("\u{FEFF}母号,空间名称,空间ID,母号角色,总席位,任务状态,子号邮箱,子号阶段,子号最终角色,子号状态,失败诊断,更新时间\n");
        for run in runs {
            let ws_name = run.workspace_name.as_deref().unwrap_or("");
            let ws_id = run.platform_workspace_id.as_deref().unwrap_or("");
            let mother_role = run.mother_role.as_deref().unwrap_or("");
            let seats = run
                .seat_limit
                .map(|s| s.to_string())
                .unwrap_or_default();

            if run.children.is_empty() {
                out.push_str(&format!(
                    "{},{},{},{},{},{},,,,,{},{}\n",
                    csv_escape(&run.mother_email),
                    csv_escape(ws_name),
                    csv_escape(ws_id),
                    csv_escape(mother_role),
                    seats,
                    csv_escape(&run.status),
                    csv_escape(run.error_msg.as_deref().unwrap_or("")),
                    csv_escape(&run.updated_at),
                ));
            } else {
                for child in &run.children {
                    out.push_str(&format!(
                        "{},{},{},{},{},{},{},{},{},{},{},{}\n",
                        csv_escape(&run.mother_email),
                        csv_escape(ws_name),
                        csv_escape(ws_id),
                        csv_escape(mother_role),
                        seats,
                        csv_escape(&run.status),
                        csv_escape(&child.email),
                        csv_escape(&child.step),
                        csv_escape(&child.role),
                        csv_escape(&child.status),
                        csv_escape(child.error_msg.as_deref().unwrap_or("")),
                        csv_escape(&child.updated_at),
                    ));
                }
            }
        }
        Ok(out)
    }

    /// 导出异常失败的母号与子号清单。
    pub async fn export_failed_accounts_txt(&self) -> AppResult<String> {
        let mut out = String::from("# 异常母号\n");
        let mothers = self.list_mothers(None, None).await?;
        for m in mothers
            .into_iter()
            .filter(|m| matches!(m.status.as_str(), "failed" | "skipped" | "partial"))
        {
            out.push_str(&format!(
                "{} | 状态={} | 原因={}\n",
                m.email,
                m.status,
                m.last_error_msg.as_deref().unwrap_or("未知")
            ));
        }
        out.push_str("\n# 异常子号\n");
        let children = self.list_children(None, None).await?;
        for c in children
            .into_iter()
            .filter(|c| c.pool_status == "invalid" || c.child_run_status.as_deref() == Some("failed"))
        {
            out.push_str(&format!(
                "{} | 归属母号={} | 阶段={} | 原因={}\n",
                c.email,
                c.mother_email.as_deref().unwrap_or("—"),
                c.child_step.as_deref().unwrap_or("—"),
                c.error_msg.as_deref().unwrap_or("未知")
            ));
        }
        Ok(out)
    }

    /// 按筛选/勾选 ID 导出母号（支持 `txt` 凭据或 `emails` 纯邮箱）。
    pub async fn export_mothers_filtered(
        &self,
        ids: Option<&[String]>,
        format: &str,
    ) -> AppResult<String> {
        if format != "emails" {
            return self.export_mothers_txt(ids).await;
        }
        let rows = sqlx::query("SELECT id, email FROM mother_accounts ORDER BY created_at ASC")
            .fetch_all(&self.pool)
            .await?;
        let filter: Option<HashSet<&str>> =
            ids.map(|list| list.iter().map(String::as_str).collect());
        let mut out = String::new();
        for row in rows {
            let id: String = row.get("id");
            if let Some(ref set) = filter {
                if !set.contains(id.as_str()) {
                    continue;
                }
            }
            out.push_str(&row.get::<String, _>("email"));
            out.push('\n');
        }
        Ok(out)
    }

    /// 按筛选/勾选 ID 导出子号（支持 `txt` 凭据或 `emails` 纯邮箱，支持 `sub2_only` 仅导出已授权入库子号）。
    pub async fn export_children_filtered(
        &self,
        ids: Option<&[String]>,
        pool_status: Option<&str>,
        format: &str,
        sub2_only: bool,
    ) -> AppResult<String> {
        let rows = sqlx::query(
            "SELECT id, email, password_enc, totp_enc, pickup_url_enc, sub2_json_enc FROM child_accounts WHERE (? IS NULL OR pool_status = ?) ORDER BY created_at ASC",
        )
        .bind(pool_status)
        .bind(pool_status)
        .fetch_all(&self.pool)
        .await?;
        let filter: Option<HashSet<&str>> =
            ids.map(|list| list.iter().map(String::as_str).collect());

        let mut out = String::new();
        for row in rows {
            let id: String = row.get("id");
            if let Some(ref set) = filter {
                if !set.contains(id.as_str()) {
                    continue;
                }
            }
            if sub2_only {
                let enc: Option<String> = row.get("sub2_json_enc");
                if !enc.as_deref().is_some_and(|s| !s.is_empty()) {
                    continue;
                }
            }
            let email: String = row.get("email");
            if format == "emails" {
                out.push_str(&email);
                out.push('\n');
                continue;
            }
            let pw = self
                .vault
                .open(&row.get::<String, _>("password_enc"))
                .map_err(AppError::internal)?;
            let totp = open_optional_vault(&self.vault, row.get("totp_enc"))?;
            let pickup = open_optional_vault(&self.vault, row.get("pickup_url_enc"))?;
            out.push_str(&format_account_export_line(
                &email,
                &pw,
                totp.as_deref(),
                pickup.as_deref(),
            ));
        }
        Ok(out)
    }

    /// 定向现场导入子号并立即为指定母号/空间创建「邀请并设所有者」批次（绝不从全局旧号池乱抽其他子号）。
    pub async fn create_direct_invite_batch(
        &self,
        mother_id: &str,
        req: DirectInviteChildrenRequest,
        settings: &AppSettings,
    ) -> AppResult<DirectInviteChildrenResponse> {
        let parsed = parse_account_lines(&req.content);
        if parsed.is_empty() {
            return Err(AppError::bad_request(
                "empty_invite_children",
                "请先粘贴或上传本次要邀请的子号列表",
            ));
        }

        let _guard = self.alloc_lock.lock().await;
        let now = now_iso();
        let mut tx = self.pool.begin().await?;

        let mother_row = sqlx::query("SELECT id, email FROM mother_accounts WHERE id = ?")
            .bind(mother_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::not_found("mother_not_found", "目标母号不存在"))?;
        let mother_email: String = mother_row.get("email");

        // 定位或创建目标 workspace_run
        let target_run_id: String = if let Some(rid) = req.run_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let row = sqlx::query(
                "SELECT id, status FROM workspace_runs WHERE id = ? AND mother_id = ?",
            )
            .bind(rid)
            .bind(mother_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::not_found("run_not_found", "指定的空间任务不存在"))?;
            if row.get::<String, _>("status") == "running" {
                return Err(AppError::conflict(
                    "run_running",
                    "该空间正在执行任务，请等待当前任务结束后再发起新邀请",
                ));
            }
            row.get("id")
        } else {
            let existing = sqlx::query(
                "SELECT id, status FROM workspace_runs WHERE mother_id = ? ORDER BY created_at ASC LIMIT 1",
            )
            .bind(mother_id)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(row) = existing {
                if row.get::<String, _>("status") == "running" {
                    return Err(AppError::conflict(
                        "run_running",
                        "该母号正在执行任务，请等待当前任务结束后再发起新邀请",
                    ));
                }
                row.get("id")
            } else {
                let new_run_id = Uuid::new_v4().to_string();
                sqlx::query(
                    r#"
                    INSERT INTO workspace_runs (
                        id, mother_id, target_count, seat_mode, run_mode, step, status, created_at, updated_at
                    ) VALUES (?, ?, 4, 'explicit', 'full', 'pending', 'queued', ?, ?)
                    "#,
                )
                .bind(&new_run_id)
                .bind(mother_id)
                .bind(&now)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
                new_run_id
            }
        };

        // 读取当前空间最近一次同步快照中的在籍成员邮箱，用于精准区分「仍在空间的已成 Owner 历史子号」与「历史失败 / 已被移出空间的子号」
        let active_snapshot_emails: Option<HashSet<String>> = sqlx::query_scalar::<_, Option<String>>(
            "SELECT snapshot_json FROM workspace_runs WHERE id = ?",
        )
        .bind(&target_run_id)
        .fetch_optional(&mut *tx)
        .await?
        .flatten()
        .and_then(|raw| serde_json::from_str::<WorkspaceSnapshotCache>(&raw).ok())
        .map(|snap| {
            snap.members
                .into_iter()
                .filter(|m| m.status == "listed")
                .map(|m| m.email.trim().to_ascii_lowercase())
                .collect()
        });

        let mut seen_in_input: HashSet<String> = HashSet::new();
        let mut imported = 0usize;
        let mut duplicate = 0usize;
        let mut invalid = 0usize;
        let mut without_totp = 0usize;
        let mut with_pickup_url = 0usize;
        let mut imported_ids = Vec::new();
        let mut rows = Vec::with_capacity(parsed.len());

        let mut next_ordinal: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(ordinal), 0) FROM workspace_run_children WHERE run_id = ?",
        )
        .bind(&target_run_id)
        .fetch_one(&mut *tx)
        .await?;

        for item in parsed {
            if let Some(err) = item.error {
                invalid += 1;
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: false,
                    has_pickup_url: false,
                    status: "invalid".into(),
                    reason: Some(err),
                });
                continue;
            }
            if item.email.eq_ignore_ascii_case(&mother_email) {
                invalid += 1;
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: item.totp_secret.is_some(),
                    has_pickup_url: item.pickup_url.is_some(),
                    status: "invalid".into(),
                    reason: Some("不能邀请母号自身作为子号".into()),
                });
                continue;
            }
            if !seen_in_input.insert(item.email.clone()) {
                duplicate += 1;
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: item.totp_secret.is_some(),
                    has_pickup_url: item.pickup_url.is_some(),
                    status: "duplicate".into(),
                    reason: Some("输入文本中邮箱重复，已去重".into()),
                });
                continue;
            }

            let password_enc = self.vault.seal(&item.password).map_err(AppError::internal)?;
            let totp_enc = match &item.totp_secret {
                Some(t) => Some(self.vault.seal(t).map_err(AppError::internal)?),
                None => {
                    without_totp += 1;
                    None
                }
            };
            let has_totp = if item.totp_secret.is_some() { 1 } else { 0 };
            let pickup_url_enc = match &item.pickup_url {
                Some(u) => {
                    with_pickup_url += 1;
                    Some(self.vault.seal(u).map_err(AppError::internal)?)
                }
                None => None,
            };
            let has_pickup_url = if item.pickup_url.is_some() { 1 } else { 0 };

            // 若子号库中已存在此邮箱，刷新其最新凭据与取件 URL 并绑定到本空间
            let existing_child_id: Option<String> =
                sqlx::query_scalar("SELECT id FROM child_accounts WHERE email = ?")
                    .bind(&item.email)
                    .fetch_optional(&mut *tx)
                    .await?;

            let child_id = if let Some(cid) = existing_child_id {
                let busy_elsewhere: i64 = sqlx::query_scalar(
                    r#"
                    SELECT COUNT(*) FROM workspace_run_children rc
                    JOIN workspace_runs r ON r.id = rc.run_id
                    WHERE rc.child_id = ? AND rc.run_id != ? AND rc.status != 'replaced' AND r.status = 'running'
                    "#,
                )
                .bind(&cid)
                .bind(&target_run_id)
                .fetch_one(&mut *tx)
                .await?;
                if busy_elsewhere > 0 {
                    invalid += 1;
                    rows.push(ImportRowOutcome {
                        line: item.line,
                        email: item.email,
                        has_totp: item.totp_secret.is_some(),
                        has_pickup_url: item.pickup_url.is_some(),
                        status: "invalid".into(),
                        reason: Some("该子号正在另一空间任务中运行".into()),
                    });
                    continue;
                }

                // 若同一子号再次被导入邀请，保留其已存入数据库的有效登录 Session（仅刷新凭据与取件 URL，免重复登录）
                sqlx::query(
                    r#"
                    UPDATE child_accounts
                    SET password_enc = ?, totp_enc = ?, has_totp = ?,
                        pickup_url_enc = ?, has_pickup_url = ?,
                        pool_status = 'assigned', updated_at = ?
                    WHERE id = ?
                    "#,
                )
                .bind(&password_enc)
                .bind(&totp_enc)
                .bind(has_totp)
                .bind(&pickup_url_enc)
                .bind(has_pickup_url)
                .bind(&now)
                .bind(&cid)
                .execute(&mut *tx)
                .await?;
                cid
            } else {
                let new_cid = Uuid::new_v4().to_string();
                sqlx::query(
                    "INSERT INTO child_accounts (id, email, password_enc, totp_enc, has_totp, pickup_url_enc, has_pickup_url, pool_status, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, 'assigned', ?, ?)",
                )
                .bind(&new_cid)
                .bind(&item.email)
                .bind(&password_enc)
                .bind(&totp_enc)
                .bind(has_totp)
                .bind(&pickup_url_enc)
                .bind(has_pickup_url)
                .bind(&now)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
                new_cid
            };

            // 绑定到目标 workspace_run_children（若已存在则按需复位为待执行）
            let existing_link = sqlx::query(
                "SELECT id, step, status FROM workspace_run_children WHERE run_id = ? AND child_id = ?",
            )
            .bind(&target_run_id)
            .bind(&child_id)
            .fetch_optional(&mut *tx)
            .await?;

            if let Some(link) = existing_link {
                let link_id: String = link.get("id");
                let prev_step: String = link.get("step");
                let prev_status: String = link.get("status");
                let still_in_snapshot = active_snapshot_emails
                    .as_ref()
                    .is_none_or(|set| set.contains(&item.email));
                if prev_status == "replaced" || prev_step != "owner" || !still_in_snapshot {
                    sqlx::query(
                        r#"
                        UPDATE workspace_run_children
                        SET step = 'assigned', status = 'pending',
                            platform_member_id = NULL, role = 'unknown',
                            error_code = NULL, error_msg = NULL, updated_at = ?
                        WHERE id = ?
                        "#,
                    )
                    .bind(&now)
                    .bind(&link_id)
                    .execute(&mut *tx)
                    .await?;
                }
            } else {
                next_ordinal += 1;
                sqlx::query(
                    r#"
                    INSERT INTO workspace_run_children (
                        id, run_id, child_id, ordinal, step, status, role, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, 'assigned', 'pending', 'unknown', ?, ?)
                    "#,
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&target_run_id)
                .bind(&child_id)
                .bind(next_ordinal)
                .bind(&now)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
            }

            imported += 1;
            imported_ids.push(child_id);
            rows.push(ImportRowOutcome {
                line: item.line,
                email: item.email,
                has_totp: item.totp_secret.is_some(),
                has_pickup_url: item.pickup_url.is_some(),
                status: "imported".into(),
                reason: None,
            });
        }

        if imported == 0 {
            let first_reason = rows
                .iter()
                .find_map(|r| r.reason.as_deref())
                .unwrap_or("未解析出有效子号");
            return Err(AppError::bad_request(
                "no_valid_invite_children",
                format!("没有可邀请的有效子号：{first_reason}"),
            ));
        }

        // 发起新一轮定向邀请时，自动归档本空间此前「未完成 / 已失败 / 已不在空间成员表」的历史绑定子号（status='replaced'），
        // 绝不再把以前失败或已被移出的旧子号顺带重新邀请（同时完整保留其 child_accounts 档案、Sub2 JSON 与日志）。
        let newly_imported_set: HashSet<&str> = imported_ids.iter().map(String::as_str).collect();
        let prev_links = sqlx::query(
            r#"
            SELECT rc.id, rc.child_id, rc.step, rc.status, c.email, c.pool_status
            FROM workspace_run_children rc
            JOIN child_accounts c ON c.id = rc.child_id
            WHERE rc.run_id = ? AND rc.status != 'replaced'
            "#,
        )
        .bind(&target_run_id)
        .fetch_all(&mut *tx)
        .await?;

        for link in prev_links {
            let cid: String = link.get("child_id");
            if newly_imported_set.contains(cid.as_str()) {
                continue;
            }
            let step: String = link.get("step");
            let status: String = link.get("status");
            let email_lc = link.get::<String, _>("email").trim().to_ascii_lowercase();
            let still_active_owner = step == "owner"
                && status == "succeeded"
                && active_snapshot_emails
                    .as_ref()
                    .is_none_or(|set| set.contains(&email_lc));

            if !still_active_owner {
                let link_id: String = link.get("id");
                sqlx::query(
                    "UPDATE workspace_run_children SET status = 'replaced', updated_at = ? WHERE id = ?",
                )
                .bind(&now)
                .bind(&link_id)
                .execute(&mut *tx)
                .await?;

                let pool_status: String = link.get("pool_status");
                if pool_status == "assigned" {
                    sqlx::query(
                        "UPDATE child_accounts SET pool_status = 'idle', updated_at = ? WHERE id = ?",
                    )
                    .bind(&now)
                    .bind(&cid)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }

        let total_active_children: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM workspace_run_children WHERE run_id = ? AND status != 'replaced'",
        )
        .bind(&target_run_id)
        .fetch_one(&mut *tx)
        .await?;

        let child_concurrency = req
            .child_concurrency
            .unwrap_or(settings.child_concurrency)
            .clamp(1, 10);
        if req.child_concurrency.is_some() {
            sqlx::query("UPDATE app_settings SET child_concurrency = ?, updated_at = ? WHERE id = 1")
                .bind(child_concurrency)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
        }

        // 将目标空间任务设为 explicit（仅邀请本次明确绑定的子号，不从全局号池自动抓号）并立即入队
        let auto_sub2_flag = if req.auto_sub2 { 1i64 } else { 0i64 };
        sqlx::query(
            r#"
            UPDATE workspace_runs
            SET status = 'queued',
                run_mode = 'full',
                seat_mode = 'explicit',
                auto_sub2 = ?,
                target_count = ?,
                error_code = NULL,
                error_msg = NULL,
                started_at = NULL,
                finished_at = NULL,
                updated_at = ?
            WHERE id = ?
            "#,
        )
        .bind(auto_sub2_flag)
        .bind(total_active_children.max(imported as i64))
        .bind(&now)
        .bind(&target_run_id)
        .execute(&mut *tx)
        .await?;

        let batch_id = Uuid::new_v4().to_string();
        let title = format!("定向邀请设 Owner · {}（{} 个子号）", mother_email, imported);
        sqlx::query(
            r#"
            INSERT INTO batch_tasks (
                id, kind, title, status, seat_mode, target_seats,
                mother_concurrency, child_concurrency, total_count,
                created_at, finished_at, updated_at
            ) VALUES (?, 'invite_owner', ?, 'running', 'explicit', ?, ?, ?, 1, ?, NULL, ?)
            "#,
        )
        .bind(&batch_id)
        .bind(&title)
        .bind(imported as i64)
        .bind(settings.mother_concurrency.clamp(1, 20))
        .bind(child_concurrency)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT INTO batch_task_items (id, batch_id, mother_id, run_id, ordinal, created_at) VALUES (?, ?, ?, ?, 1, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&batch_id)
        .bind(mother_id)
        .bind(&target_run_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        let batch = self.get_batch_detail(&batch_id).await?;
        Ok(DirectInviteChildrenResponse {
            batch,
            import_result: ImportAccountsResult {
                imported,
                updated: 0,
                duplicate,
                invalid,
                without_totp,
                with_pickup_url,
                imported_ids,
                rows,
            },
        })
    }

    // ==================== Batch Studio Tasks & Task Center ====================

    /// 创建并入队一个批量 Studio 任务（发现空间 / 邀请并设所有者），持久化批次项以便后台续看与历史审计。
    pub async fn create_batch_task(
        &self,
        req: CreateBatchRequest,
        settings: &AppSettings,
    ) -> AppResult<BatchTaskDetailView> {
        let kind = match req.kind.as_str() {
            "discover" => "discover",
            "invite_owner" => "invite_owner",
            _ => {
                return Err(AppError::bad_request(
                    "invalid_batch_kind",
                    "批次类型仅支持 discover 或 invite_owner",
                ));
            }
        };
        let run_mode = if kind == "discover" {
            "discover_only"
        } else {
            "full"
        };
        let seat_mode = if req.seat_mode == "fill_all" {
            "fill_all"
        } else {
            "cap"
        };
        let target_seats = req
            .target_seats
            .unwrap_or(settings.default_seats_per_workspace)
            .clamp(1, 20);
        let mother_concurrency = req
            .mother_concurrency
            .unwrap_or(settings.mother_concurrency)
            .clamp(1, 20);
        let child_concurrency = req
            .child_concurrency
            .unwrap_or(settings.child_concurrency)
            .clamp(1, 10);

        // 去重并保序整理目标母号 ID
        let mut unique_mothers = Vec::new();
        let mut seen_mothers = HashSet::new();
        for id in req.mother_ids {
            let trimmed = id.trim().to_string();
            if !trimmed.is_empty() && seen_mothers.insert(trimmed.clone()) {
                unique_mothers.push(trimmed);
            }
        }
        if unique_mothers.is_empty() {
            return Err(AppError::bad_request(
                "no_mothers_selected",
                "请至少选择一个母号后再启动批量任务",
            ));
        }

        let _guard = self.alloc_lock.lock().await;
        let now = now_iso();
        let mut tx = self.pool.begin().await?;

        // 若用户在 Studio 参数卡里调整了并发数，同步更新设置供调度器立即生效
        if req.mother_concurrency.is_some() || req.child_concurrency.is_some() {
            sqlx::query(
                "UPDATE app_settings SET mother_concurrency = ?, child_concurrency = ?, updated_at = ? WHERE id = 1",
            )
            .bind(mother_concurrency)
            .bind(child_concurrency)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }

        let batch_id = Uuid::new_v4().to_string();
        let title = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if kind == "discover" {
                    format!("批量发现空间 · {} 个母号", unique_mothers.len())
                } else {
                    format!("批量邀请并设 Owner · {} 个母号", unique_mothers.len())
                }
            });

        sqlx::query(
            r#"
            INSERT INTO batch_tasks (
                id, kind, title, status, seat_mode, target_seats,
                mother_concurrency, child_concurrency, total_count,
                created_at, finished_at, updated_at
            ) VALUES (?, ?, ?, 'running', ?, ?, ?, ?, 0, ?, NULL, ?)
            "#,
        )
        .bind(&batch_id)
        .bind(kind)
        .bind(&title)
        .bind(seat_mode)
        .bind(target_seats)
        .bind(mother_concurrency)
        .bind(child_concurrency)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        let mut ordinal = 1i64;
        for mother_id in &unique_mothers {
            let exists: Option<String> =
                sqlx::query_scalar("SELECT id FROM mother_accounts WHERE id = ?")
                    .bind(mother_id)
                    .fetch_optional(&mut *tx)
                    .await?;
            if exists.is_none() {
                continue;
            }

            let existing_runs = sqlx::query(
                "SELECT id, status FROM workspace_runs WHERE mother_id = ? ORDER BY created_at ASC",
            )
            .bind(mother_id)
            .fetch_all(&mut *tx)
            .await?;

            if !existing_runs.is_empty() {
                for row in existing_runs {
                    let run_id: String = row.get("id");
                    let status: String = row.get("status");
                    if !matches!(status.as_str(), "queued" | "running") {
                        // 显式入选新批次时，将历史已结束/已发现/失败/跳过任务重新入队刷新执行
                        sqlx::query(
                            r#"
                            UPDATE workspace_runs
                            SET status = 'queued',
                                run_mode = ?,
                                seat_mode = ?,
                                target_count = ?,
                                error_code = NULL,
                                error_msg = NULL,
                                started_at = NULL,
                                finished_at = NULL,
                                updated_at = ?
                            WHERE id = ?
                            "#,
                        )
                        .bind(run_mode)
                        .bind(seat_mode)
                        .bind(target_seats)
                        .bind(&now)
                        .bind(&run_id)
                        .execute(&mut *tx)
                        .await?;

                        if run_mode == "full" {
                            // 邀请模式下把先前失败但未成 Owner 的子号重置为 pending 以便继续完成
                            sqlx::query(
                                "UPDATE workspace_run_children SET status = 'pending', error_code = NULL, error_msg = NULL, updated_at = ? WHERE run_id = ? AND status = 'failed' AND step != 'owner'",
                            )
                            .bind(&now)
                            .bind(&run_id)
                            .execute(&mut *tx)
                            .await?;
                        }
                    }

                    sqlx::query(
                        "INSERT OR IGNORE INTO batch_task_items (id, batch_id, mother_id, run_id, ordinal, created_at) VALUES (?, ?, ?, ?, ?, ?)",
                    )
                    .bind(Uuid::new_v4().to_string())
                    .bind(&batch_id)
                    .bind(mother_id)
                    .bind(&run_id)
                    .bind(ordinal)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    ordinal += 1;
                }
            } else {
                let run_id = Uuid::new_v4().to_string();
                sqlx::query(
                    r#"
                    INSERT INTO workspace_runs (
                        id, mother_id, target_count, seat_mode, run_mode, step, status, created_at, updated_at
                    ) VALUES (?, ?, ?, ?, ?, 'pending', 'queued', ?, ?)
                    "#,
                )
                .bind(&run_id)
                .bind(mother_id)
                .bind(target_seats)
                .bind(seat_mode)
                .bind(run_mode)
                .bind(&now)
                .bind(&now)
                .execute(&mut *tx)
                .await?;

                sqlx::query(
                    "INSERT INTO batch_task_items (id, batch_id, mother_id, run_id, ordinal, created_at) VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&batch_id)
                .bind(mother_id)
                .bind(&run_id)
                .bind(ordinal)
                .bind(&now)
                .execute(&mut *tx)
                .await?;
                ordinal += 1;
            }
        }

        let item_total = (ordinal - 1) as i64;
        if item_total <= 0 {
            return Err(AppError::not_found(
                "mothers_not_found",
                "所选母号不存在或已被删除",
            ));
        }

        sqlx::query("UPDATE batch_tasks SET total_count = ?, updated_at = ? WHERE id = ?")
            .bind(item_total)
            .bind(&now)
            .bind(&batch_id)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;
        self.get_batch_detail(&batch_id).await
    }

    /// 获取任务中心与运行记录批次列表（按创建时间倒序，附带实时聚合统计）。
    pub async fn list_batches(&self, limit: i64) -> AppResult<Vec<BatchTaskSummaryView>> {
        let limit = limit.clamp(1, 200);
        let batch_rows = sqlx::query(
            r#"
            SELECT id, kind, title, status, seat_mode, target_seats,
                   mother_concurrency, child_concurrency, total_count,
                   created_at, finished_at, updated_at
            FROM batch_tasks
            ORDER BY created_at DESC
            LIMIT ?
            "#,
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        if batch_rows.is_empty() {
            return Ok(Vec::new());
        }

        let item_rows = sqlx::query(
            r#"
            SELECT
                i.batch_id, r.status, r.platform_workspace_id, r.mother_role,
                r.seat_used, r.seat_limit, r.error_code
            FROM batch_task_items i
            JOIN workspace_runs r ON r.id = i.run_id
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        #[derive(Default)]
        struct BatchStatAcc {
            total: usize,
            running: usize,
            queued: usize,
            succeeded: usize,
            partial: usize,
            skipped: usize,
            failed: usize,
            available_seat: usize,
            full_seat: usize,
        }

        let mut stats_map: HashMap<String, BatchStatAcc> = HashMap::new();
        let mut kind_map: HashMap<String, String> = HashMap::new();
        for b in &batch_rows {
            kind_map.insert(b.get("id"), b.get("kind"));
        }

        for r in item_rows {
            let bid: String = r.get("batch_id");
            let Some(kind) = kind_map.get(&bid) else {
                continue;
            };
            let acc = stats_map.entry(bid).or_default();
            acc.total += 1;
            let status: String = r.get("status");
            let ws_id: Option<String> = r.get("platform_workspace_id");
            let role: Option<String> = r.get("mother_role");
            let seat_used: Option<i64> = r.get("seat_used");
            let seat_limit: Option<i64> = r.get("seat_limit");
            let error_code: Option<String> = r.get("error_code");

            let remaining = match (seat_limit, seat_used) {
                (Some(limit), Some(used)) => Some((limit - used).max(0)),
                _ => None,
            };
            let is_owner = role.as_deref() == Some("owner");
            if ws_id.is_some() && is_owner {
                if matches!(error_code.as_deref(), Some("workspace_full" | "seats_full"))
                    || remaining == Some(0)
                {
                    acc.full_seat += 1;
                } else if remaining.unwrap_or(1) > 0
                    && matches!(status.as_str(), "discovered" | "completed" | "partial")
                {
                    acc.available_seat += 1;
                }
            }

            match status.as_str() {
                "running" => acc.running += 1,
                "queued" => acc.queued += 1,
                "completed" => acc.succeeded += 1,
                "discovered" => {
                    if kind == "discover" {
                        acc.succeeded += 1;
                    }
                }
                "partial" => acc.partial += 1,
                "skipped" => acc.skipped += 1,
                "failed" => acc.failed += 1,
                _ => {}
            }
        }

        let mut out = Vec::with_capacity(batch_rows.len());
        for b in batch_rows {
            let id: String = b.get("id");
            let acc = stats_map.remove(&id).unwrap_or_default();
            let total = acc.total.max(b.get::<i64, _>("total_count").max(0) as usize);
            let done = total.saturating_sub(acc.running + acc.queued);
            let raw_status: String = b.get("status");
            let effective_status = if acc.running > 0 || acc.queued > 0 {
                "running".to_string()
            } else if raw_status == "running" {
                "completed".to_string()
            } else {
                raw_status
            };

            out.push(BatchTaskSummaryView {
                id,
                kind: b.get("kind"),
                title: b.get("title"),
                status: effective_status,
                seat_mode: b.get("seat_mode"),
                target_seats: b.get("target_seats"),
                mother_concurrency: b.get("mother_concurrency"),
                child_concurrency: b.get("child_concurrency"),
                total_count: total,
                running_count: acc.running,
                queued_count: acc.queued,
                done_count: done,
                succeeded_count: acc.succeeded,
                partial_count: acc.partial,
                skipped_count: acc.skipped,
                failed_count: acc.failed,
                available_seat_mothers: acc.available_seat,
                full_seat_mothers: acc.full_seat,
                created_at: b.get("created_at"),
                finished_at: b.get("finished_at"),
                updated_at: b.get("updated_at"),
            });
        }
        Ok(out)
    }

    /// 获取单个批次的完整详情（含所有空间流水线与每条任务的步骤历史轨迹）。
    pub async fn get_batch_detail(&self, batch_id: &str) -> AppResult<BatchTaskDetailView> {
        let b = sqlx::query(
            r#"
            SELECT id, kind, title, status, seat_mode, target_seats,
                   mother_concurrency, child_concurrency, total_count,
                   created_at, finished_at, updated_at
            FROM batch_tasks
            WHERE id = ?
            "#,
        )
        .bind(batch_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::not_found("batch_not_found", "批量任务不存在"))?;

        let item_rows = sqlx::query(
            "SELECT id, mother_id, run_id, ordinal FROM batch_task_items WHERE batch_id = ? ORDER BY ordinal ASC",
        )
        .bind(batch_id)
        .fetch_all(&self.pool)
        .await?;

        let all_runs = self.list_runs(None, None).await?;
        let mut run_map: HashMap<String, WorkspaceRunView> =
            all_runs.into_iter().map(|r| (r.id.clone(), r)).collect();

        // 仅拉取本批次启动时间之后的执行步骤轨迹（避免把几小时前的老日志混入本轮浮层；历史全量日志仍可在终端日志弹窗查看）
        let batch_created_at: String = b.get("created_at");
        let log_rows = sqlx::query(
            r#"
            SELECT l.run_id, l.stage, l.level, l.message, l.proxy_tag, l.duration_ms, l.created_at
            FROM execution_logs l
            WHERE l.run_id IN (SELECT run_id FROM batch_task_items WHERE batch_id = ?)
              AND l.created_at >= ?
            ORDER BY l.id ASC
            "#,
        )
        .bind(batch_id)
        .bind(&batch_created_at)
        .fetch_all(&self.pool)
        .await?;

        let mut trail_by_run: HashMap<String, Vec<StepTrailEntry>> = HashMap::new();
        for lr in log_rows {
            if let Some(rid) = lr.get::<Option<String>, _>("run_id") {
                let entry = trail_by_run.entry(rid).or_default();
                entry.push(StepTrailEntry {
                    stage: lr.get("stage"),
                    level: lr.get("level"),
                    message: lr.get("message"),
                    proxy_tag: lr.get("proxy_tag"),
                    duration_ms: lr.get("duration_ms"),
                    created_at: lr.get("created_at"),
                });
            }
        }
        for trail in trail_by_run.values_mut() {
            if trail.len() > 40 {
                let drop_n = trail.len() - 40;
                trail.drain(0..drop_n);
            }
        }

        let kind: String = b.get("kind");
        let mut items = Vec::with_capacity(item_rows.len());
        let mut running = 0usize;
        let mut queued = 0usize;
        let mut succeeded = 0usize;
        let mut partial = 0usize;
        let mut skipped = 0usize;
        let mut failed = 0usize;
        let mut available_seat = 0usize;
        let mut full_seat = 0usize;

        for ir in item_rows {
            let run_id: String = ir.get("run_id");
            let Some(run) = run_map.remove(&run_id) else {
                continue;
            };
            let remaining = match (run.seat_limit, run.seat_used) {
                (Some(limit), Some(used)) => Some((limit - used).max(0)),
                _ => None,
            };
            let is_owner = run.mother_role.as_deref() == Some("owner");
            if run.platform_workspace_id.is_some() && is_owner {
                if matches!(
                    run.error_code.as_deref(),
                    Some("workspace_full" | "seats_full")
                ) || remaining == Some(0)
                {
                    full_seat += 1;
                } else if remaining.unwrap_or(1) > 0
                    && matches!(run.status.as_str(), "discovered" | "completed" | "partial")
                {
                    available_seat += 1;
                }
            }
            match run.status.as_str() {
                "running" => running += 1,
                "queued" => queued += 1,
                "completed" => succeeded += 1,
                "discovered" => {
                    if kind == "discover" {
                        succeeded += 1;
                    }
                }
                "partial" => partial += 1,
                "skipped" => skipped += 1,
                "failed" => failed += 1,
                _ => {}
            }
            let trail = trail_by_run.remove(&run_id).unwrap_or_default();
            items.push(BatchTaskItemView {
                item_id: ir.get("id"),
                ordinal: ir.get("ordinal"),
                mother_id: ir.get("mother_id"),
                run,
                trail,
            });
        }

        let total = items.len();
        let done = total.saturating_sub(running + queued);
        let raw_status: String = b.get("status");
        let effective_status = if running > 0 || queued > 0 {
            "running".to_string()
        } else if raw_status == "running" {
            "completed".to_string()
        } else {
            raw_status
        };

        Ok(BatchTaskDetailView {
            summary: BatchTaskSummaryView {
                id: b.get("id"),
                kind,
                title: b.get("title"),
                status: effective_status,
                seat_mode: b.get("seat_mode"),
                target_seats: b.get("target_seats"),
                mother_concurrency: b.get("mother_concurrency"),
                child_concurrency: b.get("child_concurrency"),
                total_count: total,
                running_count: running,
                queued_count: queued,
                done_count: done,
                succeeded_count: succeeded,
                partial_count: partial,
                skipped_count: skipped,
                failed_count: failed,
                available_seat_mothers: available_seat,
                full_seat_mothers: full_seat,
                created_at: b.get("created_at"),
                finished_at: b.get("finished_at"),
                updated_at: b.get("updated_at"),
            },
            items,
        })
    }

    /// 停止指定批次尚未派发的排队任务（不强杀正在收尾的运行项）。
    pub async fn stop_batch_task(&self, batch_id: &str) -> AppResult<BatchTaskDetailView> {
        let now = now_iso();
        let exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM batch_tasks WHERE id = ?")
                .bind(batch_id)
                .fetch_optional(&self.pool)
                .await?;
        if exists.is_none() {
            return Err(AppError::not_found("batch_not_found", "批量任务不存在"));
        }

        sqlx::query(
            r#"
            UPDATE workspace_runs
            SET status = 'paused',
                error_code = 'batch_stopped',
                error_msg = '已手动停止派发，可随时重试续跑',
                updated_at = ?
            WHERE status = 'queued'
              AND id IN (SELECT run_id FROM batch_task_items WHERE batch_id = ?)
            "#,
        )
        .bind(&now)
        .bind(batch_id)
        .execute(&self.pool)
        .await?;

        sqlx::query(
            "UPDATE batch_tasks SET status = 'stopped', finished_at = COALESCE(finished_at, ?), updated_at = ? WHERE id = ?",
        )
        .bind(&now)
        .bind(&now)
        .bind(batch_id)
        .execute(&self.pool)
        .await?;

        self.get_batch_detail(batch_id).await
    }

    /// 批量重试某批次下所有失败 / 部分完成 / 已暂停项。
    pub async fn retry_batch_failed(&self, batch_id: &str) -> AppResult<BatchTaskDetailView> {
        let _guard = self.alloc_lock.lock().await;
        let now = now_iso();
        let batch_row = sqlx::query(
            "SELECT kind, seat_mode, target_seats FROM batch_tasks WHERE id = ?",
        )
        .bind(batch_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::not_found("batch_not_found", "批量任务不存在"))?;

        let kind: String = batch_row.get("kind");
        let seat_mode: String = batch_row.get("seat_mode");
        let target_seats: i64 = batch_row.get("target_seats");
        let run_mode = if kind == "discover" {
            "discover_only"
        } else {
            "full"
        };

        let mut tx = self.pool.begin().await?;
        let retry_runs: Vec<String> = sqlx::query_scalar(
            r#"
            SELECT r.id
            FROM workspace_runs r
            JOIN batch_task_items i ON i.run_id = r.id
            WHERE i.batch_id = ? AND r.status IN ('failed', 'partial', 'paused')
            "#,
        )
        .bind(batch_id)
        .fetch_all(&mut *tx)
        .await?;

        if retry_runs.is_empty() {
            return Err(AppError::conflict(
                "no_failed_items",
                "当前批次没有需要重试的失败、部分完成或已暂停项",
            ));
        }

        for run_id in &retry_runs {
            sqlx::query(
                r#"
                UPDATE workspace_runs
                SET status = 'queued',
                    run_mode = ?,
                    seat_mode = ?,
                    target_count = ?,
                    error_code = NULL,
                    error_msg = NULL,
                    finished_at = NULL,
                    updated_at = ?
                WHERE id = ?
                "#,
            )
            .bind(run_mode)
            .bind(&seat_mode)
            .bind(target_seats)
            .bind(&now)
            .bind(run_id)
            .execute(&mut *tx)
            .await?;

            if run_mode == "full" {
                sqlx::query(
                    "UPDATE workspace_run_children SET status = 'pending', error_code = NULL, error_msg = NULL, updated_at = ? WHERE run_id = ? AND status = 'failed' AND step != 'owner'",
                )
                .bind(&now)
                .bind(run_id)
                .execute(&mut *tx)
                .await?;
            }
        }

        sqlx::query(
            "UPDATE batch_tasks SET status = 'running', finished_at = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(&now)
        .bind(batch_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        self.get_batch_detail(batch_id).await
    }

    /// 当单个 run 结束或状态变化时，同步刷新包含该 run 的所有批次状态与结束时间。
    pub async fn sync_batch_statuses_for_run(&self, run_id: &str) -> AppResult<()> {
        let now = now_iso();
        let batch_ids: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT batch_id FROM batch_task_items WHERE run_id = ?",
        )
        .bind(run_id)
        .fetch_all(&self.pool)
        .await?;

        for batch_id in batch_ids {
            let active: i64 = sqlx::query_scalar(
                r#"
                SELECT COUNT(*)
                FROM workspace_runs r
                JOIN batch_task_items i ON i.run_id = r.id
                WHERE i.batch_id = ? AND r.status IN ('queued', 'running')
                "#,
            )
            .bind(&batch_id)
            .fetch_one(&self.pool)
            .await?;

            if active == 0 {
                sqlx::query(
                    r#"
                    UPDATE batch_tasks
                    SET status = CASE WHEN status = 'running' THEN 'completed' ELSE status END,
                        finished_at = COALESCE(finished_at, ?),
                        updated_at = ?
                    WHERE id = ?
                    "#,
                )
                .bind(&now)
                .bind(&now)
                .bind(&batch_id)
                .execute(&self.pool)
                .await?;
            } else {
                sqlx::query("UPDATE batch_tasks SET updated_at = ? WHERE id = ?")
                    .bind(&now)
                    .bind(&batch_id)
                    .execute(&self.pool)
                    .await?;
            }
        }
        Ok(())
    }

    /// 当用户在 Studio 弹窗内对单个失败项点「单条重试」时，唤醒所属批次为 running 状态以便进度条与任务中心实时同步。
    pub async fn reactivate_batches_for_run(&self, run_id: &str) -> AppResult<()> {
        let now = now_iso();
        let res = sqlx::query(
            r#"
            UPDATE batch_tasks
            SET status = 'running', finished_at = NULL, updated_at = ?
            WHERE id IN (SELECT batch_id FROM batch_task_items WHERE run_id = ?)
            "#,
        )
        .bind(&now)
        .bind(run_id)
        .execute(&self.pool)
        .await?;
        let _ = res;
        Ok(())
    }

    // ==================== 日志自动清理、SQLite 热备份与加密包导出/恢复 ====================

    /// 统计当前执行日志总条数。
    pub async fn log_count(&self) -> AppResult<i64> {
        let cnt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM execution_logs")
            .fetch_one(&self.pool)
            .await?;
        Ok(cnt)
    }

    /// 按保留天数清理过期执行日志并执行 `PRAGMA optimize`（retention_days <= 0 时不删日志，仅优化索引）。
    pub async fn cleanup_old_logs(&self, retention_days: i64) -> AppResult<usize> {
        let mut deleted = 0usize;
        if retention_days > 0 {
            let cutoff = (Utc::now() - chrono::Duration::days(retention_days)).to_rfc3339();
            let res = sqlx::query("DELETE FROM execution_logs WHERE created_at < ?")
                .bind(&cutoff)
                .execute(&self.pool)
                .await?;
            deleted = res.rows_affected() as usize;
        }
        let _ = sqlx::query("PRAGMA optimize").execute(&self.pool).await;
        Ok(deleted)
    }

    /// 使用 SQLite `VACUUM INTO` 创建 WAL 一致性热备份快照，并自动滚动保留最近 7 份。
    pub async fn create_hot_backup(&self, data_dir: &Path) -> AppResult<BackupFileView> {
        let backup_dir = data_dir.join("backups");
        std::fs::create_dir_all(&backup_dir)
            .map_err(|e| AppError::internal(format!("创建备份目录失败: {e}")))?;

        let ts = Utc::now().format("%Y%m%d-%H%M%S").to_string();
        let filename = format!("teamseatwatch-{ts}.db");
        let dest = backup_dir.join(&filename);
        let dest_escaped = dest
            .to_string_lossy()
            .replace('\\', "/")
            .replace('\'', "''");

        // 如同一秒已生成则先清理旧同名文件再热备
        let _ = std::fs::remove_file(&dest);
        sqlx::query(&format!("VACUUM INTO '{dest_escaped}'"))
            .execute(&self.pool)
            .await
            .map_err(|e| AppError::internal(format!("SQLite 热备份失败: {e}")))?;

        // 自动滚动保留最近 7 份自动热备份（不删除 pre-restore-* 安全快照）
        let mut auto_backups: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(&backup_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with("teamseatwatch-") && name.ends_with(".db") {
                    Some((name, e.path()))
                } else {
                    None
                }
            })
            .collect();
        auto_backups.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, old_path) in auto_backups.into_iter().skip(7) {
            let _ = std::fs::remove_file(old_path);
        }

        let size_bytes = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        Ok(BackupFileView {
            filename,
            size_bytes,
            created_at: now_iso(),
        })
    }

    /// 列出 `data/backups` 目录下的所有热备份文件（按时间倒序）。
    pub fn list_backups(data_dir: &Path) -> Vec<BackupFileView> {
        let backup_dir = data_dir.join("backups");
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&backup_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.ends_with(".db") {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let created_at = meta
                    .modified()
                    .ok()
                    .map(|t| DateTime::<Utc>::from(t).to_rfc3339())
                    .unwrap_or_else(now_iso);
                out.push(BackupFileView {
                    filename: name,
                    size_bytes: meta.len(),
                    created_at,
                });
            }
        }
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        out
    }

    /// 打包带用户口令加密的完整资产归档 `.tswbak`（包含一致性热备 SQLite + `master.key`，支持换机无缝迁移）。
    pub async fn export_encrypted_backup_bundle(
        &self,
        data_dir: &Path,
        passphrase: &str,
    ) -> AppResult<Vec<u8>> {
        use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};

        let key_path = data_dir.join("master.key");
        let master_key_hex = std::fs::read_to_string(&key_path)
            .map_err(|e| AppError::internal(format!("读取主密钥失败: {e}")))?
            .trim()
            .to_string();

        let tmp_dir = data_dir.join("backups");
        std::fs::create_dir_all(&tmp_dir)
            .map_err(|e| AppError::internal(format!("创建临时备份目录失败: {e}")))?;
        let tmp_db = tmp_dir.join(format!("bundle-tmp-{}.db", Uuid::new_v4()));
        let escaped = tmp_db
            .to_string_lossy()
            .replace('\\', "/")
            .replace('\'', "''");

        let vacuum_res = sqlx::query(&format!("VACUUM INTO '{escaped}'"))
            .execute(&self.pool)
            .await;
        if let Err(e) = vacuum_res {
            let _ = std::fs::remove_file(&tmp_db);
            return Err(AppError::internal(format!("生成一致性数据库快照失败: {e}")));
        }

        let db_bytes = std::fs::read(&tmp_db).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_db);
            AppError::internal(format!("读取临时快照失败: {e}"))
        })?;
        let _ = std::fs::remove_file(&tmp_db);

        let bundle_json = serde_json::json!({
            "format": "tsw-encrypted-backup",
            "version": 1,
            "createdAt": now_iso(),
            "masterKeyHex": master_key_hex,
            "dbBase64": BASE64.encode(db_bytes),
        });
        let raw_payload =
            serde_json::to_vec(&bundle_json).map_err(|e| AppError::internal(e.to_string()))?;
        crate::crypto::seal_with_passphrase(passphrase, &raw_payload)
            .map_err(|msg| AppError::bad_request("invalid_backup_passphrase", msg))
    }

    /// 校验并解密 `.tswbak` 备份包，先自动做一份还原前安全热备，再暂存至 `data/restore_pending/`（下次重启工作台时自动原子替换生效，避免 Windows SQLite 文件句柄锁冲突）。
    pub async fn stage_restore_encrypted_backup_bundle(
        &self,
        data_dir: &Path,
        passphrase: &str,
        bundle_bytes: &[u8],
    ) -> AppResult<String> {
        use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};

        let plain = crate::crypto::open_with_passphrase(passphrase, bundle_bytes)
            .map_err(|msg| AppError::bad_request("backup_decrypt_failed", msg))?;
        let val: serde_json::Value = serde_json::from_slice(&plain)
            .map_err(|_| AppError::bad_request("backup_corrupted", "备份包结构无效"))?;

        let key_hex = val
            .get("masterKeyHex")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let decoded_key = hex::decode(key_hex)
            .map_err(|_| AppError::bad_request("backup_corrupted", "备份包内主密钥格式无效"))?;
        if decoded_key.len() != 32 {
            return Err(AppError::bad_request(
                "backup_corrupted",
                "备份包内主密钥长度异常",
            ));
        }

        let db_b64 = val
            .get("dbBase64")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let db_bytes = BASE64
            .decode(db_b64)
            .map_err(|_| AppError::bad_request("backup_corrupted", "备份包内数据库数据解码失败"))?;
        if db_bytes.len() < 16 || &db_bytes[..16] != b"SQLite format 3\0" {
            return Err(AppError::bad_request(
                "backup_corrupted",
                "备份包内不是合法的 SQLite 数据库文件",
            ));
        }

        // 先为当前数据生成一份还原前保底热备份
        let _ = self.create_hot_backup(data_dir).await;

        let staging = data_dir.join("restore_pending");
        std::fs::create_dir_all(&staging)
            .map_err(|e| AppError::internal(format!("创建还原暂存目录失败: {e}")))?;
        std::fs::write(staging.join("master.key"), key_hex)
            .map_err(|e| AppError::internal(format!("写入待还原主密钥失败: {e}")))?;
        std::fs::write(staging.join("teamseatwatch.db"), &db_bytes)
            .map_err(|e| AppError::internal(format!("写入待还原数据库失败: {e}")))?;

        let created_at = val
            .get("createdAt")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("未知时间");
        Ok(format!(
            "备份校验与解密成功（快照时间：{created_at}，已自动备份当前数据）。请重启工作台（关闭窗口后重新双击 start.bat），系统启动瞬间将自动完成原子还原！"
        ))
    }

    /// 启动阶段（打开 SQLite 之前）自动应用已校验的 `restore_pending/` 待还原备份。
    pub fn apply_pending_restore_if_exists(data_dir: &Path) -> Result<bool, String> {
        let staging = data_dir.join("restore_pending");
        let staged_db = staging.join("teamseatwatch.db");
        let staged_key = staging.join("master.key");
        if !staged_db.exists() || !staged_key.exists() {
            return Ok(false);
        }

        let backup_dir = data_dir.join("backups");
        let _ = std::fs::create_dir_all(&backup_dir);
        let ts = Utc::now().format("%Y%m%d-%H%M%S").to_string();

        let live_db = data_dir.join("teamseatwatch.db");
        let live_key = data_dir.join("master.key");
        if live_db.exists() {
            let _ = std::fs::copy(&live_db, backup_dir.join(format!("pre-restore-{ts}.db")));
        }
        if live_key.exists() {
            let _ = std::fs::copy(&live_key, backup_dir.join(format!("pre-restore-{ts}.key")));
        }

        // 清理旧 WAL / SHM，确保还原后的单一数据库文件完全干净
        let _ = std::fs::remove_file(data_dir.join("teamseatwatch.db-wal"));
        let _ = std::fs::remove_file(data_dir.join("teamseatwatch.db-shm"));

        std::fs::copy(&staged_key, &live_key)
            .map_err(|e| format!("应用待还原主密钥失败: {e}"))?;
        std::fs::copy(&staged_db, &live_db)
            .map_err(|e| format!("应用待还原数据库失败: {e}"))?;
        let _ = std::fs::remove_dir_all(&staging);
        Ok(true)
    }
}

fn open_optional_vault(vault: &Vault, enc: Option<String>) -> AppResult<Option<String>> {
    match enc {
        Some(v) if !v.is_empty() => Ok(Some(vault.open(&v).map_err(AppError::internal)?)),
        _ => Ok(None),
    }
}

/// 统一导出行格式：尽量保留用户原 4 段或 3 段结构。
fn format_account_export_line(
    email: &str,
    pw: &str,
    totp: Option<&str>,
    pickup_url: Option<&str>,
) -> String {
    match (totp.filter(|s| !s.is_empty()), pickup_url.filter(|s| !s.is_empty())) {
        (Some(t), Some(u)) => format!("{email}----{pw}----{t}----{u}\n"),
        (None, Some(u)) => format!("{email}----{pw}--------{u}\n"),
        (Some(t), None) => format!("{email}----{pw}----{t}\n"),
        (None, None) => format!("{email}----{pw}\n"),
    }
}

fn csv_escape(input: &str) -> String {
    if input.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", input.replace('"', "\"\""))
    } else {
        input.to_string()
    }
}

/// 隐藏自定义代理模板中的密码段，仅用于界面展示。
fn mask_proxy_template(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        if let Some((userinfo, host)) = rest.rsplit_once('@') {
            if let Some((user, _pass)) = userinfo.split_once(':') {
                return format!("{scheme}://{user}:******@{host}");
            }
            return format!("{scheme}://******@{host}");
        }
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn import_and_atomic_allocate_children() {
        let vault = Vault::from_bytes([9u8; 32]);
        let db = Database::connect_memory(vault).await;

        let m = db
            .import_mothers("mother1@example.com----pass1----JBSWY3DPEHPK3PXP\nmother2@example.com---pass2")
            .await
            .unwrap();
        assert_eq!(m.imported, 2);
        assert_eq!(m.without_totp, 1);

        let c = db
            .import_children(
                "c1@example.com----p1----JBSWY3DPEHPK3PXP\nc2@example.com----p2\nc3@example.com|p3|JBSWY3DPEHPK3PXP\nc4@example.com\tp4\nc5@example.com----p5",
            )
            .await
            .unwrap();
        assert_eq!(c.imported, 5);
        assert_eq!(c.without_totp, 3);

        let run_ids = db.enqueue_mother_runs(&m.imported_ids[..1], "full", 4).await.unwrap();
        assert_eq!(run_ids.len(), 1);

        let allocated = db.allocate_children_for_run(&run_ids[0], 4, &[]).await.unwrap();
        assert_eq!(allocated.len(), 4);

        // 替换失败子号会拿到第 5 个空闲子号
        let replaced = db
            .replace_failed_child(&run_ids[0], &allocated[0].child_id)
            .await
            .unwrap();
        assert_eq!(replaced.email, "c5@example.com");
    }

    #[tokio::test]
    async fn concurrent_mother_allocations_never_share_same_child_and_settings_preserve_auth() {
        let vault = Vault::from_bytes([13u8; 32]);
        let db = Database::connect_memory(vault).await;

        let m = db
            .import_mothers("m1@ex.com----p1\nm2@ex.com----p2")
            .await
            .unwrap();
        let _ = db
            .import_children(
                "c1@ex.com----p1\nc2@ex.com----p2\nc3@ex.com----p3\nc4@ex.com----p4\nc5@ex.com----p5\nc6@ex.com----p6",
            )
            .await
            .unwrap();

        let runs = db.enqueue_mother_runs(&m.imported_ids, "full", 4).await.unwrap();
        assert_eq!(runs.len(), 2);

        let (a, b) = tokio::join!(
            db.allocate_children_for_run(&runs[0], 4, &[]),
            db.allocate_children_for_run(&runs[1], 4, &[])
        );
        let a = a.unwrap();
        let b = b.unwrap();
        let set_a: HashSet<_> = a.iter().map(|c| c.child_id.clone()).collect();
        let set_b: HashSet<_> = b.iter().map(|c| c.child_id.clone()).collect();
        assert!(set_a.is_disjoint(&set_b), "two mothers must never receive the same child");
        assert_eq!(set_a.len() + set_b.len(), 6);

        // 启用远程密码后，再传 remote_auth_enabled: None 更新并发数，不应误关闭远程密码保护
        let enabled = db
            .update_settings(UpdateSettingsRequest {
                default_seats_per_workspace: 4,
                mother_concurrency: 3,
                child_concurrency: 4,
                proxy_max_retries: 3,
                remote_auth_enabled: Some(true),
                remote_password: Some("secret-123456".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(enabled.remote_auth_enabled);

        let after_partial = db
            .update_settings(UpdateSettingsRequest {
                default_seats_per_workspace: 5,
                mother_concurrency: 6,
                child_concurrency: 4,
                proxy_max_retries: 3,
                remote_auth_enabled: None,
                remote_password: None,
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(after_partial.remote_auth_enabled);
        assert_eq!(after_partial.default_seats_per_workspace, 5);
    }

    #[tokio::test]
    async fn direct_invite_batch_imports_four_part_children_and_exports_pickup_url() {
        let vault = Vault::from_bytes([21u8; 32]);
        let db = Database::connect_memory(vault).await;

        let pickup = "https://remail.best/pickup?email=child123456%40example.com&token=st_00000000-0000-0000-0000-000000000000";
        let m = db
            .import_mothers(&format!(
                "mother@example.com----MotherPass----JBSWY3DPEHPK3PXP----{pickup}"
            ))
            .await
            .unwrap();
        assert_eq!(m.imported, 1);
        assert_eq!(m.with_pickup_url, 1);
        let mat = db.get_mother_material(&m.imported_ids[0]).await.unwrap();
        assert_eq!(mat.pickup_url.as_deref(), Some(pickup));

        let settings = db.get_settings().await.unwrap();
        let resp = db
            .create_direct_invite_batch(
                &m.imported_ids[0],
                DirectInviteChildrenRequest {
                    content: format!(
                        "child123456@example.com----DemoPass123!@----JBSWY3DPEHPK3PXP----{pickup}\nchild2@example.com----Pass2----JBSWY3DPEHPK3PXP"
                    ),
                    run_id: None,
                    child_concurrency: Some(2),
                    auto_sub2: true,
                },
                &settings,
            )
            .await
            .unwrap();

        assert_eq!(resp.import_result.imported, 2);
        assert_eq!(resp.import_result.with_pickup_url, 1);
        assert_eq!(resp.batch.items.len(), 1);
        assert_eq!(resp.batch.items[0].run.seat_mode, "explicit");
        assert_eq!(resp.batch.items[0].run.children.len(), 2);
        assert!(resp.batch.items[0].run.children[0].has_pickup_url);
        assert!(!resp.batch.items[0].run.children[1].has_pickup_url);

        let exported = db
            .export_run_children_txt(&resp.batch.items[0].run.id)
            .await
            .unwrap();
        assert!(exported.contains(pickup));
    }

    #[tokio::test]
    async fn direct_invite_retires_previous_failed_and_removed_children() {
        let vault = Vault::from_bytes([43u8; 32]);
        let db = Database::connect_memory(vault).await;

        let m = db
            .import_mothers("mother-clean@example.com----Pass123!----JBSWY3DPEHPK3PXP")
            .await
            .unwrap();
        let settings = db.get_settings().await.unwrap();

        // 第一轮导入 3 个子号：A(后续失败)、B(已成 Owner 且仍在空间)、C(曾成 Owner 但后续在外部被移出空间)
        let round1 = db
            .create_direct_invite_batch(
                &m.imported_ids[0],
                DirectInviteChildrenRequest {
                    content: "old-failed@example.com----P1----JBSWY3DPEHPK3PXP\nstill-owner@example.com----P2----JBSWY3DPEHPK3PXP\nremoved-owner@example.com----P3----JBSWY3DPEHPK3PXP".into(),
                    run_id: None,
                    child_concurrency: Some(2),
                    auto_sub2: false,
                },
                &settings,
            )
            .await
            .unwrap();
        let run_id = round1.batch.items[0].run.id.clone();
        let c_failed = &round1.import_result.imported_ids[0];
        let c_still = &round1.import_result.imported_ids[1];
        let c_removed = &round1.import_result.imported_ids[2];

        db.update_run_child(&run_id, c_failed, "assigned", "failed", None, None, None, Some("err"), Some("boom"))
            .await
            .unwrap();
        db.update_run_child(&run_id, c_still, "owner", "succeeded", Some("mem-1"), Some("owner"), None, None, None)
            .await
            .unwrap();
        db.update_run_child(&run_id, c_removed, "owner", "succeeded", Some("mem-2"), Some("owner"), None, None, None)
            .await
            .unwrap();
        db.update_run_progress(&run_id, "done", "partial", None, None, None, true)
            .await
            .unwrap();
        db.save_run_snapshot(
            &run_id,
            &WorkspaceSnapshotCache {
                synced_at: now_iso(),
                subscription_active: true,
                active_until: None,
                seat_limit: 5,
                seat_used: 2,
                held_seats_default: 0,
                pending_invites_default: 0,
                remaining_default_seats: 3,
                members: vec![
                    WorkspaceMemberSummary {
                        member_id: "mem-m".into(),
                        email: "mother-clean@example.com".into(),
                        role: "owner".into(),
                        seat_type: "default".into(),
                        status: "listed".into(),
                    },
                    WorkspaceMemberSummary {
                        member_id: "mem-1".into(),
                        email: "still-owner@example.com".into(),
                        role: "owner".into(),
                        seat_type: "default".into(),
                        status: "listed".into(),
                    },
                ],
                invites: vec![],
            },
        )
        .await
        .unwrap();

        // 第二轮定向导入 1 个新子号 D
        let round2 = db
            .create_direct_invite_batch(
                &m.imported_ids[0],
                DirectInviteChildrenRequest {
                    content: "brand-new@example.com----P4----JBSWY3DPEHPK3PXP".into(),
                    run_id: Some(run_id.clone()),
                    child_concurrency: Some(2),
                    auto_sub2: false,
                },
                &settings,
            )
            .await
            .unwrap();

        let active_emails: Vec<String> = round2.batch.items[0]
            .run
            .children
            .iter()
            .map(|c| c.email.clone())
            .collect();
        // 旧失败子号 old-failed 与已被移出的 removed-owner 均被自动归档剔除；仅保留仍在空间的 still-owner + 本轮新导入的 brand-new
        assert!(!active_emails.contains(&"old-failed@example.com".to_string()));
        assert!(!active_emails.contains(&"removed-owner@example.com".to_string()));
        assert!(active_emails.contains(&"still-owner@example.com".to_string()));
        assert!(active_emails.contains(&"brand-new@example.com".to_string()));
        assert_eq!(active_emails.len(), 2);
    }

    #[tokio::test]
    async fn mother_remark_updates_without_clearing_session_and_supports_search() {
        let vault = Vault::from_bytes([31u8; 32]);
        let db = Database::connect_memory(vault).await;

        let imp = db
            .import_mothers("alpha-mother@example.com----Secret123!----JBSWY3DPEHPK3PXP")
            .await
            .unwrap();
        let id = &imp.imported_ids[0];

        let sess = StoredPersonalSession {
            access_token: "tok-live".into(),
            device_id: "dev-1".into(),
            cookies: vec![],
            expires_at: (Utc::now() + chrono::Duration::hours(2)).to_rfc3339(),
            session_expires_at: None,
        };
        db.save_mother_session(id, &sess).await.unwrap();

        db.update_mother_material(
            id,
            UpdateAccountMaterialRequest {
                remark: Some("  美区一号主力车  ".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let matched = db.list_mothers(Some("主力车"), None).await.unwrap();
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].remark, "美区一号主力车");
        assert!(
            matched[0].has_valid_session,
            "updating remark alone must preserve cached session"
        );

        // 验证空间专属 Token 加密持久化至 SQLite，并在清理母号会话时联动清空
        let run_ids = db.enqueue_mother_runs(&[id.clone()], "discover_only", 4).await.unwrap();
        let ws_access = crate::protocol::workspace::WorkspaceAccess {
            workspace_id: "ws-persist-1".into(),
            access_token: "ws-bearer-secret".into(),
            device_id: "dev-1".into(),
            session_id: "sess-1".into(),
            cookies: vec![],
            expires_at: Utc::now() + chrono::Duration::minutes(40),
        };
        db.save_run_workspace_access(&run_ids[0], &ws_access)
            .await
            .unwrap();
        let loaded = db
            .get_run_workspace_access(&run_ids[0], "ws-persist-1")
            .await
            .unwrap()
            .expect("persisted workspace access should load");
        assert_eq!(loaded.access_token, "ws-bearer-secret");

        db.clear_mother_session(id).await.unwrap();
        assert!(
            db.get_run_workspace_access(&run_ids[0], "ws-persist-1")
                .await
                .unwrap()
                .is_none(),
            "clearing mother session should also clear workspace access"
        );
    }

    #[tokio::test]
    async fn activity_telemetry_aggregates_buckets_and_mother_sparklines() {
        let vault = Vault::from_bytes([23u8; 32]);
        let db = Database::connect_memory(vault).await;
        let imported = db
            .import_mothers("m1@example.com----Pass1----JBSWY3DPEHPK3PXP\nm2@example.com----Pass2")
            .await
            .unwrap();
        let m1 = &imported.imported_ids[0];
        let m2 = &imported.imported_ids[1];

        db.append_log(
            None,
            Some(m1),
            Some("m1@example.com".into()),
            None,
            None,
            "mother",
            "discover",
            "info",
            None,
            Some(200),
            Some(1200),
            None,
            "discover ok",
        )
        .await
        .unwrap();
        db.append_log(
            None,
            Some(m1),
            Some("m1@example.com".into()),
            None,
            None,
            "mother",
            "grant_owner",
            "info",
            None,
            Some(200),
            Some(800),
            None,
            "grant owner ok",
        )
        .await
        .unwrap();
        db.append_log(
            None,
            Some(m2),
            Some("m2@example.com".into()),
            None,
            None,
            "mother",
            "login",
            "error",
            None,
            Some(502),
            Some(3000),
            Some("network"),
            "login failed",
        )
        .await
        .unwrap();

        let global = db.activity_telemetry("24h", None).await.unwrap();
        assert_eq!(global.range, "24h");
        assert_eq!(global.buckets.len(), 24);
        assert_eq!(global.total_events, 3);
        assert_eq!(global.error_events, 1);
        assert_eq!(global.owner_events, 1);
        assert_eq!(global.mother_sparklines.len(), 2);
        assert_eq!(global.mother_sparklines[m1].avg_latency_ms, 1000);
        assert_eq!(global.mother_sparklines[m1].last_latency_ms, Some(800));
        assert_eq!(global.mother_sparklines[m1].sparkline.len(), 12);

        let only_m1 = db.activity_telemetry("1h", Some(m1)).await.unwrap();
        assert_eq!(only_m1.range, "1h");
        assert_eq!(only_m1.buckets.len(), 20);
        assert_eq!(only_m1.total_events, 2);
        assert_eq!(only_m1.error_events, 0);
        assert_eq!(only_m1.mother_sparklines.len(), 2);
    }

    #[tokio::test]
    async fn sub2_json_persists_encrypted_merges_and_exports_original_material_line() {
        let vault = Vault::from_bytes([29u8; 32]);
        let db = Database::connect_memory(vault).await;
        let imported = db
            .import_children(
                "c1@example.com----Pass1!----JBSWY3DPEHPK3PXP----https://remail.best/pickup?email=c1%40example.com&token=st_demo1\nc2@example.com----Pass2!----JBSWY3DPEHPK3PXP",
            )
            .await
            .unwrap();
        let c1 = &imported.imported_ids[0];
        let c2 = &imported.imported_ids[1];

        let json1 = r#"{"type":"sub2api-data","version":1,"exported_at":"2026-12-30T00:00:00Z","proxies":[],"accounts":[{"name":"oauth---c1@example.com","platform":"openai","type":"oauth"}]}"#;
        let json2 = r#"{"type":"sub2api-data","version":1,"exported_at":"2026-12-30T00:00:00Z","proxies":[],"accounts":[{"name":"oauth---c2@example.com","platform":"openai","type":"oauth"}]}"#;

        db.save_child_sub2_json(c1, json1, Some("ws-1"), Some("2027-01-10T00:00:00Z"))
            .await
            .unwrap();
        db.save_child_sub2_json(c2, json2, Some("ws-2"), Some("2027-01-10T00:00:00Z"))
            .await
            .unwrap();

        let (email1, loaded1) = db.get_child_sub2_json(c1).await.unwrap();
        assert_eq!(email1, "c1@example.com");
        assert!(loaded1.contains("oauth---c1@example.com"));

        let (count, _ids, merged) = db
            .export_children_sub2_bundle(Some(&[c1.clone(), c2.clone()]), None)
            .await
            .unwrap();
        assert_eq!(count, 2);
        let merged_val: serde_json::Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(merged_val["type"], "sub2api-data");
        assert_eq!(merged_val["accounts"].as_array().unwrap().len(), 2);

        let (mat_email, mat_line) = db.export_single_child_material_line(c1).await.unwrap();
        assert_eq!(mat_email, "c1@example.com");
        assert_eq!(
            mat_line,
            "c1@example.com----Pass1!----JBSWY3DPEHPK3PXP----https://remail.best/pickup?email=c1%40example.com&token=st_demo1"
        );
    }

    #[tokio::test]
    async fn child_remark_health_expiring_mother_sub2_bound_proxy_and_backup_roundtrip() {
        let tmp_dir =
            std::env::temp_dir().join(format!("tsw-backup-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let key_path = tmp_dir.join("master.key");
        let db_path = tmp_dir.join("teamseatwatch.db");
        let vault = Vault::load_or_create(&key_path).unwrap();
        let db = Database::connect(&db_path, vault).await.unwrap();

        // 1. 母号专属代理绑定 + 母号本人 Sub2 JSON 加密落盘
        let m = db
            .import_mothers("m-sub2@example.com----Pass1!----JBSWY3DPEHPK3PXP")
            .await
            .unwrap();
        let mid = &m.imported_ids[0];
        db.update_mother_material(
            mid,
            UpdateAccountMaterialRequest {
                bound_proxy_url: Some("socks5h://u1:secret@127.0.0.1:10809".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            db.get_mother_bound_proxy(mid).await.unwrap().as_deref(),
            Some("socks5h://u1:secret@127.0.0.1:10809")
        );
        let mothers = db.list_mothers(None, None).await.unwrap();
        assert!(mothers[0].has_bound_proxy);
        assert!(mothers[0].bound_proxy_masked.as_deref().unwrap().contains("******"));

        let m_json = r#"{"type":"sub2api-data","version":1,"exported_at":"2026-12-30T00:00:00Z","proxies":[],"accounts":[{"name":"oauth---m-sub2@example.com","platform":"openai","type":"oauth","credentials":{"email":"m-sub2@example.com"},"extra":{}}]}"#;
        db.save_mother_sub2_json(mid, m_json, Some("ws-m1"), Some("2027-01-15T00:00:00Z"))
            .await
            .unwrap();
        let (_, loaded_m_json) = db.get_mother_sub2_json(mid).await.unwrap();
        assert!(loaded_m_json.contains("oauth---m-sub2@example.com"));

        // 2. 子号备注、体检状态、48h 临期扫描与仅导出已授权子号
        let c = db
            .import_children("c-exp@example.com----P1!\nc-fresh@example.com----P2!")
            .await
            .unwrap();
        let c_exp = &c.imported_ids[0];
        let _c_fresh = &c.imported_ids[1];
        db.update_child_material(
            c_exp,
            UpdateAccountMaterialRequest {
                remark: Some("客户A交付组".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        db.update_child_health(c_exp, "healthy_team", Some("team"), None)
            .await
            .unwrap();
        let soon_iso = (Utc::now() + chrono::Duration::hours(12)).to_rfc3339();
        let c_json = r#"{"type":"sub2api-data","version":1,"exported_at":"2026-12-30T00:00:00Z","proxies":[],"accounts":[{"name":"oauth---c-exp@example.com","platform":"openai","type":"oauth","credentials":{"email":"c-exp@example.com"},"extra":{}}]}"#;
        db.save_child_sub2_json(c_exp, c_json, Some("ws-m1"), Some(&soon_iso))
            .await
            .unwrap();

        let expiring = db.list_expiring_sub2_child_ids(48).await.unwrap();
        assert_eq!(expiring, vec![c_exp.clone()]);

        let only_sub2_txt = db
            .export_children_filtered(None, None, "txt", true)
            .await
            .unwrap();
        assert!(only_sub2_txt.contains("c-exp@example.com"));
        assert!(!only_sub2_txt.contains("c-fresh@example.com"));

        let searched = db.list_children(Some("客户A"), None).await.unwrap();
        assert_eq!(searched.len(), 1);
        assert_eq!(searched[0].health_status, "healthy_team");

        // 3. 热备份 + 口令加密包导出与暂存还原验证
        let hot = db.create_hot_backup(&tmp_dir).await.unwrap();
        assert!(hot.size_bytes > 0);
        assert!(!Database::list_backups(&tmp_dir).is_empty());

        let bundle = db
            .export_encrypted_backup_bundle(&tmp_dir, "doraemon-pass-2026")
            .await
            .unwrap();
        let msg = db
            .stage_restore_encrypted_backup_bundle(&tmp_dir, "doraemon-pass-2026", &bundle)
            .await
            .unwrap();
        assert!(msg.contains("自动完成原子还原"));
        assert!(tmp_dir.join("restore_pending").join("teamseatwatch.db").exists());

        drop(db);
        let applied = Database::apply_pending_restore_if_exists(&tmp_dir).unwrap();
        assert!(applied);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn import_supports_fifth_remark_and_update_existing_upsert() {
        let vault = Vault::from_bytes([47u8; 32]);
        let db = Database::connect_memory(vault).await;

        let line1 = "u1@example.com----OldPass1!----JBSWY3DPEHPK3PXP----https://remail.best/pickup?email=u1%40example.com&token=st_old----一期车";
        let first = db.import_children_with_options(line1, false).await.unwrap();
        assert_eq!(first.imported, 1);
        assert_eq!(first.updated, 0);
        let list1 = db.list_children(Some("一期车"), None).await.unwrap();
        assert_eq!(list1.len(), 1);
        assert_eq!(list1[0].remark, "一期车");

        // 默认跳过重复
        let dup = db.import_children_with_options(line1, false).await.unwrap();
        assert_eq!(dup.imported, 0);
        assert_eq!(dup.duplicate, 1);

        // 开启覆盖更新 -> 刷新密码、取件 URL 与备注
        let line2 = "u1@example.com----NewPass2!----JBSWY3DPEHPK3PXP----https://remail.best/pickup?email=u1%40example.com&token=st_new----二期主力";
        let up = db.import_children_with_options(line2, true).await.unwrap();
        assert_eq!(up.imported, 0);
        assert_eq!(up.updated, 1);
        let mat = db.get_child_material(&first.imported_ids[0]).await.unwrap();
        assert_eq!(mat.password, "NewPass2!");
        assert!(mat.pickup_url.unwrap().contains("st_new"));
        let list2 = db.list_children(Some("二期主力"), None).await.unwrap();
        assert_eq!(list2.len(), 1);
    }
}
