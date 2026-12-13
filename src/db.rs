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
    target_count INTEGER NOT NULL DEFAULT 4,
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

        Ok(())
    }

    /// 启动时自动清理上次异常退出的 running 状态，将运行中任务安全回退为 paused，便于用户一键续跑。
    async fn recover_interrupted_runs(&self) -> Result<(), String> {
        let now = now_iso();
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

        Ok(())
    }

    // ==================== Settings ====================

    pub async fn get_settings(&self) -> AppResult<AppSettings> {
        let row = sqlx::query(
            "SELECT default_seats_per_workspace, mother_concurrency, child_concurrency, proxy_max_retries, remote_auth_enabled, remote_password_hash FROM app_settings WHERE id = 1",
        )
        .fetch_one(&self.pool)
        .await?;

        let hash: Option<String> = row.get("remote_password_hash");
        Ok(AppSettings {
            default_seats_per_workspace: row.get("default_seats_per_workspace"),
            mother_concurrency: row.get("mother_concurrency"),
            child_concurrency: row.get("child_concurrency"),
            proxy_max_retries: row.get("proxy_max_retries"),
            remote_auth_enabled: row.get::<i64, _>("remote_auth_enabled") != 0,
            remote_password_set: hash.as_deref().is_some_and(|v| !v.is_empty()),
        })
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
            "SELECT remote_auth_enabled, remote_password_hash FROM app_settings WHERE id = 1",
        )
        .fetch_one(&self.pool)
        .await?;
        let current_enabled = current_row.get::<i64, _>("remote_auth_enabled") != 0;
        let current_hash: Option<String> = current_row.get("remote_password_hash");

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

        sqlx::query(
            "UPDATE app_settings SET default_seats_per_workspace = ?, mother_concurrency = ?, child_concurrency = ?, proxy_max_retries = ?, remote_auth_enabled = ?, remote_password_hash = ?, updated_at = ? WHERE id = 1",
        )
        .bind(req.default_seats_per_workspace)
        .bind(req.mother_concurrency)
        .bind(req.child_concurrency)
        .bind(req.proxy_max_retries)
        .bind(if enabled { 1 } else { 0 })
        .bind(&new_hash)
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

    pub async fn import_mothers(&self, content: &str) -> AppResult<ImportAccountsResult> {
        let parsed = parse_account_lines(content);
        let mut tx = self.pool.begin().await?;
        let existing_rows = sqlx::query("SELECT email FROM mother_accounts")
            .fetch_all(&mut *tx)
            .await?;
        let mut seen: HashSet<String> = existing_rows
            .into_iter()
            .map(|r| r.get::<String, _>("email"))
            .collect();

        let mut imported = 0usize;
        let mut duplicate = 0usize;
        let mut invalid = 0usize;
        let mut without_totp = 0usize;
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
                    status: "invalid".into(),
                    reason: Some(err),
                });
                continue;
            }
            if !seen.insert(item.email.clone()) {
                duplicate += 1;
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: item.totp_secret.is_some(),
                    status: "duplicate".into(),
                    reason: Some("母号已存在或文本内重复".into()),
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

            sqlx::query(
                "INSERT INTO mother_accounts (id, email, password_enc, totp_enc, has_totp, status, current_step, created_at, updated_at) VALUES (?, ?, ?, ?, ?, 'pending', 'pending', ?, ?)",
            )
            .bind(&id)
            .bind(&item.email)
            .bind(&password_enc)
            .bind(&totp_enc)
            .bind(has_totp)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            imported += 1;
            imported_ids.push(id);
            rows.push(ImportRowOutcome {
                line: item.line,
                email: item.email,
                has_totp: item.totp_secret.is_some(),
                status: "imported".into(),
                reason: None,
            });
        }

        tx.commit().await?;
        Ok(ImportAccountsResult {
            imported,
            duplicate,
            invalid,
            without_totp,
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
                m.id, m.email, m.has_totp, m.session_expires_at, m.status, m.current_step,
                m.last_error_code, m.last_error_msg, m.created_at, m.updated_at,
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
                r.mother_role, r.seat_used, r.seat_limit, r.status,
                (SELECT COUNT(*) FROM workspace_run_children c WHERE c.run_id = r.id AND c.step = 'owner' AND c.status = 'succeeded') AS owner_count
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
                    owner_count: wr.get("owner_count"),
                    status: wr.get("status"),
                });
        }

        let now = Utc::now();
        let search_lc = search.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
        let status_opt = status_filter.map(str::trim).filter(|s| !s.is_empty());

        let mut list = Vec::with_capacity(rows.len());
        for row in rows {
            let id: String = row.get("id");
            let email: String = row.get("email");
            let status: String = row.get("status");
            let workspaces = ws_by_mother.remove(&id).unwrap_or_default();
            if let Some(ref q) = search_lc {
                let hit_ws = workspaces
                    .iter()
                    .any(|w| w.name.to_ascii_lowercase().contains(q));
                if !email.contains(q) && !hit_ws {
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

            list.push(MotherAccountView {
                id,
                email,
                has_totp: row.get::<i64, _>("has_totp") != 0,
                has_valid_session,
                session_expires_at,
                status,
                current_step: row.get("current_step"),
                workspace_count: row.get("workspace_count"),
                owner_children_count: row.get("owner_children_count"),
                workspaces,
                last_error_code: row.get("last_error_code"),
                last_error_msg: row.get("last_error_msg"),
                created_at: row.get("created_at"),
                updated_at: row.get("updated_at"),
            });
        }
        Ok(list)
    }

    pub async fn get_mother_material(&self, mother_id: &str) -> AppResult<AccountMaterial> {
        let row = sqlx::query(
            "SELECT id, email, password_enc, totp_enc FROM mother_accounts WHERE id = ?",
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

        Ok(AccountMaterial {
            id: row.get("id"),
            email: row.get("email"),
            password,
            totp_secret,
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
        sqlx::query(
            "UPDATE mother_accounts SET session_enc = NULL, session_expires_at = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(now_iso())
        .bind(mother_id)
        .execute(&self.pool)
        .await?;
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

        Ok(())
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

    pub async fn import_children(&self, content: &str) -> AppResult<ImportAccountsResult> {
        let parsed = parse_account_lines(content);
        let mut tx = self.pool.begin().await?;
        let existing_rows = sqlx::query("SELECT email FROM child_accounts")
            .fetch_all(&mut *tx)
            .await?;
        let mut seen: HashSet<String> = existing_rows
            .into_iter()
            .map(|r| r.get::<String, _>("email"))
            .collect();

        let mut imported = 0usize;
        let mut duplicate = 0usize;
        let mut invalid = 0usize;
        let mut without_totp = 0usize;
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
                    status: "invalid".into(),
                    reason: Some(err),
                });
                continue;
            }
            if !seen.insert(item.email.clone()) {
                duplicate += 1;
                rows.push(ImportRowOutcome {
                    line: item.line,
                    email: item.email,
                    has_totp: item.totp_secret.is_some(),
                    status: "duplicate".into(),
                    reason: Some("子号已存在或文本内重复".into()),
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

            sqlx::query(
                "INSERT INTO child_accounts (id, email, password_enc, totp_enc, has_totp, pool_status, created_at, updated_at) VALUES (?, ?, ?, ?, ?, 'idle', ?, ?)",
            )
            .bind(&id)
            .bind(&item.email)
            .bind(&password_enc)
            .bind(&totp_enc)
            .bind(has_totp)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            imported += 1;
            imported_ids.push(id);
            rows.push(ImportRowOutcome {
                line: item.line,
                email: item.email,
                has_totp: item.totp_secret.is_some(),
                status: "imported".into(),
                reason: None,
            });
        }

        tx.commit().await?;
        Ok(ImportAccountsResult {
            imported,
            duplicate,
            invalid,
            without_totp,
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
                c.id, c.email, c.has_totp, c.session_expires_at, c.pool_status, c.created_at, c.updated_at,
                rc.run_id, rc.step AS child_step, rc.status AS child_run_status, rc.error_code, rc.error_msg,
                r.workspace_name, m.email AS mother_email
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
            let pool_status: String = row.get("pool_status");
            if let Some(ref q) = search_lc {
                if !email.contains(q) {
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

            list.push(ChildAccountView {
                id: row.get("id"),
                email,
                has_totp: row.get::<i64, _>("has_totp") != 0,
                has_valid_session,
                pool_status,
                run_id: row.get("run_id"),
                mother_email: row.get("mother_email"),
                workspace_name: row.get("workspace_name"),
                child_step: row.get("child_step"),
                child_run_status: row.get("child_run_status"),
                error_code: row.get("error_code"),
                error_msg: row.get("error_msg"),
                created_at: row.get("created_at"),
                updated_at: row.get("updated_at"),
            });
        }
        Ok(list)
    }

    pub async fn get_child_material(&self, child_id: &str) -> AppResult<AccountMaterial> {
        let row = sqlx::query(
            "SELECT id, email, password_enc, totp_enc FROM child_accounts WHERE id = ?",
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

        Ok(AccountMaterial {
            id: row.get("id"),
            email: row.get("email"),
            password,
            totp_secret,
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
            SELECT id, email, has_totp FROM child_accounts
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
            ordinal,
            step: "assigned".into(),
            status: "pending".into(),
            platform_member_id: None,
            role: "unknown".into(),
            active_proxy_tag: None,
            error_code: None,
            error_msg: None,
            updated_at: now,
        })
    }

    pub async fn list_run_children(&self, run_id: &str) -> AppResult<Vec<WorkspaceRunChildView>> {
        let rows = sqlx::query(
            r#"
            SELECT
                rc.id, rc.run_id, rc.child_id, c.email, c.has_totp, rc.ordinal,
                rc.step, rc.status, rc.platform_member_id, rc.role, rc.active_proxy_tag,
                rc.error_code, rc.error_msg, rc.updated_at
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
            .map(|r| WorkspaceRunChildView {
                id: r.get("id"),
                run_id: r.get("run_id"),
                child_id: r.get("child_id"),
                email: r.get("email"),
                has_totp: r.get::<i64, _>("has_totp") != 0,
                ordinal: r.get("ordinal"),
                step: r.get("step"),
                status: r.get("status"),
                platform_member_id: r.get("platform_member_id"),
                role: r.get("role"),
                active_proxy_tag: r.get("active_proxy_tag"),
                error_code: r.get("error_code"),
                error_msg: r.get("error_msg"),
                updated_at: r.get("updated_at"),
            })
            .collect())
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

    /// 当单个母号发现多个可管理空间时，为第 2 个及以后的空间创建独立流水线记录。
    pub async fn create_sibling_workspace_run(
        &self,
        mother_id: &str,
        platform_workspace_id: &str,
        workspace_name: &str,
        mother_role: &str,
        target_count: i64,
        run_mode: &str,
    ) -> AppResult<String> {
        // 若该母号+空间已存在记录则复用
        if let Some(existing) = sqlx::query_scalar::<_, String>(
            "SELECT id FROM workspace_runs WHERE mother_id = ? AND platform_workspace_id = ? LIMIT 1",
        )
        .bind(mother_id)
        .bind(platform_workspace_id)
        .fetch_optional(&self.pool)
        .await?
        {
            return Ok(existing);
        }

        let id = Uuid::new_v4().to_string();
        let now = now_iso();
        sqlx::query(
            r#"
            INSERT INTO workspace_runs (
                id, mother_id, platform_workspace_id, workspace_name, mother_role,
                target_count, run_mode, step, status, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, 'discover', 'queued', ?, ?)
            "#,
        )
        .bind(&id)
        .bind(mother_id)
        .bind(platform_workspace_id)
        .bind(workspace_name)
        .bind(mother_role)
        .bind(target_count)
        .bind(run_mode)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        Ok(id)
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
                rc.id, rc.run_id, rc.child_id, c.email, c.has_totp, rc.ordinal,
                rc.step, rc.status, rc.platform_member_id, rc.role, rc.active_proxy_tag,
                rc.error_code, rc.error_msg, rc.updated_at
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
            children_by_run.entry(run_id.clone()).or_default().push(
                WorkspaceRunChildView {
                    id: cr.get("id"),
                    run_id,
                    child_id: cr.get("child_id"),
                    email: cr.get("email"),
                    has_totp: cr.get::<i64, _>("has_totp") != 0,
                    ordinal: cr.get("ordinal"),
                    step: cr.get("step"),
                    status: cr.get("status"),
                    platform_member_id: cr.get("platform_member_id"),
                    role: cr.get("role"),
                    active_proxy_tag: cr.get("active_proxy_tag"),
                    error_code: cr.get("error_code"),
                    error_msg: cr.get("error_msg"),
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
                run_mode: r.get("run_mode"),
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

        Ok(DashboardStats {
            total_mothers,
            pending_mothers,
            running_runs,
            completed_runs,
            attention_runs,
            idle_children,
            owner_children,
            total_children,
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
        limit: i64,
    ) -> AppResult<Vec<ExecutionLogView>> {
        let limit = limit.clamp(1, 500);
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

    // ==================== Export Helpers ====================

    /// 导出指定状态的子号明文材料（`email----password----totp` 或 `email----password`）。
    pub async fn export_children_txt(&self, pool_status: Option<&str>) -> AppResult<String> {
        let rows = sqlx::query(
            "SELECT email, password_enc, totp_enc FROM child_accounts WHERE (? IS NULL OR pool_status = ?) ORDER BY created_at ASC",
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
            let totp_enc: Option<String> = row.get("totp_enc");
            match totp_enc {
                Some(enc) if !enc.is_empty() => {
                    let totp = self.vault.open(&enc).map_err(AppError::internal)?;
                    out.push_str(&format!("{email}----{pw}----{totp}\n"));
                }
                _ => out.push_str(&format!("{email}----{pw}\n")),
            }
        }
        Ok(out)
    }

    /// 导出选中母号明文材料。
    pub async fn export_mothers_txt(&self, ids: Option<&[String]>) -> AppResult<String> {
        let rows = sqlx::query(
            "SELECT id, email, password_enc, totp_enc FROM mother_accounts ORDER BY created_at ASC",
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
            let totp_enc: Option<String> = row.get("totp_enc");
            match totp_enc {
                Some(enc) if !enc.is_empty() => {
                    let totp = self.vault.open(&enc).map_err(AppError::internal)?;
                    out.push_str(&format!("{email}----{pw}----{totp}\n"));
                }
                _ => out.push_str(&format!("{email}----{pw}\n")),
            }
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
            })
            .await
            .unwrap();
        assert!(after_partial.remote_auth_enabled);
        assert_eq!(after_partial.default_seats_per_workspace, 5);
    }
}
