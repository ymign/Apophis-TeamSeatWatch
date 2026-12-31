use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use futures::stream::{self, StreamExt};
use rand::Rng;
use tokio::sync::{Notify, broadcast};

use crate::db::{Database, now_iso};
use crate::error::{AppError, AppResult};
use crate::models::{
    AccountMaterial, AppSettings, AuthorizeChildrenSub2Response, CheckChildrenHealthResponse,
    SseEvent, StoredPersonalSession, WorkspaceMemberSummary, WorkspaceRunView,
    WorkspaceSnapshotCache,
};
use crate::protocol::{
    AccountHttp, ProtocolError,
    actions::{
        accept_workspace_invitation, grant_workspace_owner, remove_workspace_member,
        revoke_workspace_invite, send_workspace_invitation, set_workspace_member_role,
    },
    login::{LoginPreference, login_personal},
    oauth::{
        authorize_codex_sub2, classify_sub2_error_code, inspect_account_health, refresh_codex_sub2,
    },
    workspace::{
        DiscoveredWorkspace, WorkspaceAccess, discover_workspaces, exchange_workspace_token,
        read_workspace_members, read_workspace_snapshot,
    },
};
use crate::proxy::{ProxyManager, StickyLease};

/// 多母号并发流水线调度引擎：
/// - 支持全局暂停 / 恢复、动态调整母号并发与单空间子号并发；
/// - 严格执行「一账号一条按需 Sticky 代理走完」与「单子号隔离失败不阻塞同空间其余子号」；
/// - 每个步骤实时写库并通过 SSE 推送前端刷新双层步骤条与结构化日志流。
#[derive(Clone)]
pub struct PipelineEngine {
    db: Database,
    proxy: ProxyManager,
    events: broadcast::Sender<SseEvent>,
    paused: Arc<AtomicBool>,
    notify: Arc<Notify>,
    /// 正在执行的任务槽位映射：`run_id -> mother_id`（同时阻止同一母号多空间并发触发双 IP 风控）。
    active_runs: Arc<Mutex<HashMap<String, String>>>,
    /// 正在执行 Sub2API Codex OAuth 授权的子号集合，防止同子号并发重复授权。
    active_sub2_children: Arc<Mutex<HashSet<String>>>,
    /// Sub2 批量授权取消代次：点击「停止授权」后递增，所有旧代次尚未开始的排队子号与重试立即安全退出。
    sub2_cancel_gen: Arc<AtomicU64>,
    /// 正在执行 Sub2API OAuth 授权的母号集合。
    active_sub2_mothers: Arc<Mutex<HashSet<String>>>,
    /// 正在执行存活/封号/掉车体检的子号集合与取消代次。
    active_health_children: Arc<Mutex<HashSet<String>>>,
    health_cancel_gen: Arc<AtomicU64>,
}

/// RAII 子号体检并发槽位守卫。
struct HealthChildGuard {
    engine: PipelineEngine,
    child_id: String,
}

impl Drop for HealthChildGuard {
    fn drop(&mut self) {
        self.engine
            .active_health_children
            .lock()
            .unwrap()
            .remove(&self.child_id);
        let _ = self.engine.events.send(SseEvent::StatsChanged);
    }
}

/// RAII 母号 Sub2 授权并发槽位守卫。
struct Sub2MotherGuard {
    engine: PipelineEngine,
    mother_id: String,
}

impl Drop for Sub2MotherGuard {
    fn drop(&mut self) {
        self.engine
            .active_sub2_mothers
            .lock()
            .unwrap()
            .remove(&self.mother_id);
        let _ = self.engine.events.send(SseEvent::StatsChanged);
    }
}

/// RAII 子号 Sub2 授权并发槽位守卫。
struct Sub2ChildGuard {
    engine: PipelineEngine,
    child_id: String,
    run_id: Option<String>,
}

impl Drop for Sub2ChildGuard {
    fn drop(&mut self) {
        self.engine
            .active_sub2_children
            .lock()
            .unwrap()
            .remove(&self.child_id);
        if let Some(ref rid) = self.run_id {
            let _ = self
                .engine
                .events
                .send(SseEvent::RunUpdated { run_id: rid.clone() });
        }
        let _ = self.engine.events.send(SseEvent::StatsChanged);
    }
}

/// RAII 并发槽位守卫：即使异步任务异常退出或 panic，也会自动归还槽位并通知调度器派发下一任务。
struct RunSlotGuard {
    engine: PipelineEngine,
    run_id: String,
}

impl Drop for RunSlotGuard {
    fn drop(&mut self) {
        self.engine.active_runs.lock().unwrap().remove(&self.run_id);
        let _ = self.engine.events.send(SseEvent::RunUpdated {
            run_id: self.run_id.clone(),
        });
        let _ = self.engine.events.send(SseEvent::StatsChanged);
        self.engine.notify.notify_one();
    }
}

impl PipelineEngine {
    pub fn new(db: Database, proxy: ProxyManager, events: broadcast::Sender<SseEvent>) -> Self {
        Self {
            db,
            proxy,
            events,
            paused: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
            active_runs: Arc::new(Mutex::new(HashMap::new())),
            active_sub2_children: Arc::new(Mutex::new(HashSet::new())),
            sub2_cancel_gen: Arc::new(AtomicU64::new(0)),
            active_sub2_mothers: Arc::new(Mutex::new(HashSet::new())),
            active_health_children: Arc::new(Mutex::new(HashSet::new())),
            health_cancel_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn active_health_count(&self) -> usize {
        self.active_health_children.lock().unwrap().len()
    }

    /// 后台守护维护协程：
    /// 1. 按 `log_retention_days` 自动清理过期日志并执行 `PRAGMA optimize`；
    /// 2. 按 `auto_backup_enabled` 每日自动执行一次 WAL 一致性 `VACUUM INTO` 热备份（滚动保留 7 份）；
    /// 3. 按 `auto_refresh_sub2_enabled` 每小时巡检 48h 内临期 Sub2 子号并自动触发轻量 `refresh_token` 续期。
    pub fn spawn_maintenance_loop(self, data_dir: std::path::PathBuf) {
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(18)).await;
            let mut interval = tokio::time::interval(Duration::from_secs(3600));
            loop {
                interval.tick().await;
                let Ok(settings) = self.db.get_settings().await else {
                    continue;
                };

                // 1. 日志保留清理
                if settings.log_retention_days > 0 {
                    if let Ok(cleaned) = self.db.cleanup_old_logs(settings.log_retention_days).await
                    {
                        if cleaned > 0 {
                            tracing::info!(
                                cleaned,
                                retention_days = settings.log_retention_days,
                                "自动清理过期执行日志完成"
                            );
                        }
                    }
                }

                // 2. 每日 SQLite 热备份（距上次自动热备超过 20 小时自动补一份）
                if settings.auto_backup_enabled {
                    let backups = Database::list_backups(&data_dir);
                    let need_backup = backups
                        .iter()
                        .find(|b| b.filename.starts_with("teamseatwatch-"))
                        .and_then(|b| chrono::DateTime::parse_from_rfc3339(&b.created_at).ok())
                        .map(|dt| {
                            chrono::Utc::now() - dt.with_timezone(&chrono::Utc)
                                >= chrono::Duration::hours(20)
                        })
                        .unwrap_or(true);
                    if need_backup {
                        match self.db.create_hot_backup(&data_dir).await {
                            Ok(file) => tracing::info!(
                                filename = %file.filename,
                                size_bytes = file.size_bytes,
                                "每日自动 SQLite 热备份完成"
                            ),
                            Err(err) => tracing::warn!(error = %err, "自动热备份失败"),
                        }
                    }
                }

                // 3. 临期 48h Sub2 Token 自动轻量续期
                if settings.auto_refresh_sub2_enabled {
                    if let Ok(expiring_ids) = self.db.list_expiring_sub2_child_ids(48).await {
                        if !expiring_ids.is_empty() {
                            tracing::info!(
                                count = expiring_ids.len(),
                                "巡检到临期 Sub2 子号，自动启动轻量续期"
                            );
                            let _ = self
                                .trigger_children_sub2_auth(
                                    expiring_ids,
                                    None,
                                    None,
                                    "auto".to_string(),
                                )
                                .await;
                        }
                    }
                }
            }
        });
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::Relaxed);
        let _ = self.events.send(SseEvent::StatsChanged);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::Relaxed);
        self.notify.notify_one();
        let _ = self.events.send(SseEvent::StatsChanged);
    }

    pub fn wake(&self) {
        self.notify.notify_one();
    }

    /// 抢占母号级互斥槽位（用于移除成员/改角色/撤回邀请等管理写操作，阻止与同母号流水线并发触发双写或风控）。
    fn acquire_mother_action_guard(&self, run_id: &str, mother_id: &str) -> AppResult<RunSlotGuard> {
        let mut active = self.active_runs.lock().unwrap();
        if active.contains_key(run_id) || active.values().any(|mid| mid == mother_id) {
            return Err(AppError::conflict(
                "mother_busy",
                "该母号当前有正在执行的任务或成员操作，请稍候片刻再试",
            ));
        }
        let action_key = format!("admin:{run_id}:{}", uuid::Uuid::new_v4());
        active.insert(action_key.clone(), mother_id.to_string());
        Ok(RunSlotGuard {
            engine: self.clone(),
            run_id: action_key,
        })
    }

    /// 启动后台调度协程，按设置的母号并发数持续认领 queued 任务并派发独立异步流水线。
    pub fn spawn_dispatcher(self) {
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(2));
            loop {
                tokio::select! {
                    _ = self.notify.notified() => {}
                    _ = interval.tick() => {}
                }
                if self.is_paused() {
                    continue;
                }
                if let Err(err) = self.dispatch_available().await {
                    tracing::error!(error = %err, "pipeline dispatch error");
                }
            }
        });
    }

    async fn dispatch_available(&self) -> AppResult<()> {
        let settings = self.db.get_settings().await?;
        let max_mothers = settings.mother_concurrency.max(1) as usize;

        let active_count = self.active_runs.lock().unwrap().len();
        if active_count >= max_mothers {
            return Ok(());
        }

        let queued = self.db.list_runs(Some("queued"), None).await?;
        let mut slots = max_mothers.saturating_sub(active_count);

        for run in queued {
            if slots == 0 || self.is_paused() {
                break;
            }
            {
                let mut active = self.active_runs.lock().unwrap();
                // 同一 run 或同一母号的兄弟空间正在执行时，串行排队避免同母号双 IP 并发风控
                if active.contains_key(&run.id) || active.values().any(|mid| mid == &run.mother_id) {
                    continue;
                }
                active.insert(run.id.clone(), run.mother_id.clone());
            }
            slots -= 1;

            let engine = self.clone();
            let run_id = run.id.clone();
            tokio::spawn(async move {
                let _slot_guard = RunSlotGuard {
                    engine: engine.clone(),
                    run_id: run_id.clone(),
                };
                engine.execute_run(&run_id).await;
                let _ = engine.db.sync_batch_statuses_for_run(&run_id).await;
            });
        }

        Ok(())
    }

    /// 触发单个流水线任务重试（从断点继续，已完成步骤自动幂等跳过）。
    pub async fn retry_run(&self, run_id: &str) -> AppResult<WorkspaceRunView> {
        let run = self.db.get_run_view(run_id).await?;
        if run.status == "running" {
            return Err(AppError::conflict("run_running", "该任务正在运行中"));
        }
        // 把任务下失败的子号重新置为 pending 便于重试
        for child in &run.children {
            if child.status == "failed" && child.step != "owner" {
                self.db
                    .update_run_child(
                        run_id,
                        &child.child_id,
                        &child.step,
                        "pending",
                        None,
                        None,
                        None,
                        None,
                        None,
                    )
                    .await?;
            }
        }
        // 仅当任务已经发现成功（status == "discovered"）且用户点击继续时，升级为 full；
        // 若是在「批量发现空间 Studio」中重试失败/暂停项，保留 discover_only 不误触邀请流程。
        if run.status == "discovered" {
            self.db.set_run_mode(run_id, "full").await?;
        }
        self.db
            .update_run_progress(run_id, &run.step, "queued", None, None, None, false)
            .await?;
        let _ = self.db.reactivate_batches_for_run(run_id).await;
        let _ = self.events.send(SseEvent::RunUpdated {
            run_id: run_id.to_string(),
        });
        let _ = self.events.send(SseEvent::StatsChanged);
        self.resume();
        self.db.get_run_view(run_id).await
    }

    /// 针对单个失败子号重置并重新触发其所属空间流水线（其余已完成子号自动跳过）。
    pub async fn retry_single_child(&self, run_id: &str, child_id: &str) -> AppResult<WorkspaceRunView> {
        let run = self.db.get_run_view(run_id).await?;
        if run.status == "running" {
            return Err(AppError::conflict(
                "run_running",
                "所属空间任务正在运行中，请等待本轮结束后再单号重试",
            ));
        }
        let target = run
            .children
            .iter()
            .find(|c| c.child_id == child_id)
            .ok_or_else(|| AppError::not_found("child_not_in_run", "该空间任务下不存在此子号"))?;

        if target.step == "owner" {
            return Err(AppError::conflict("already_owner", "该子号已是所有者，无需重试"));
        }

        // 若子号之前因为资料失效标为 invalid，改回 assigned 允许重登
        self.db.update_child_pool_status(child_id, "assigned").await?;
        self.db
            .update_run_child(
                run_id,
                child_id,
                &target.step,
                "pending",
                None,
                None,
                None,
                None,
                None,
            )
            .await?;
        // 若原任务是「仅发现空间」模式，点击继续跑完整流程时自动升级为 full 模式
        if run.status == "discovered" || run.run_mode == "discover_only" {
            self.db.set_run_mode(run_id, "full").await?;
        }
        self.db
            .update_run_progress(run_id, &run.step, "queued", None, None, None, false)
            .await?;
        let _ = self.db.reactivate_batches_for_run(run_id).await;

        self.emit_log(
            Some(run_id),
            Some(&run.mother_id),
            Some(run.mother_email.clone()),
            Some(child_id),
            Some(target.email.clone()),
            "child",
            "retry",
            "info",
            None,
            None,
            None,
            None,
            format!("已手动触发子号 {} 单号重试，流水线重新入队", target.email),
        )
        .await;

        let _ = self.events.send(SseEvent::RunUpdated {
            run_id: run_id.to_string(),
        });
        let _ = self.events.send(SseEvent::StatsChanged);
        self.resume();
        self.db.get_run_view(run_id).await
    }

    /// 核心母号全自动流水线执行器（保证母号全程仅绑定一条按需 Sticky 代理链路）。
    async fn execute_run(&self, run_id: &str) {
        let Ok(run) = self.db.get_run_view(run_id).await else {
            return;
        };
        let Ok(settings) = self.db.get_settings().await else {
            return;
        };
        let Ok(mother_material) = self.db.get_mother_material(&run.mother_id).await else {
            return;
        };

        let mother_id = run.mother_id.clone();
        let mother_email = run.mother_email.clone();

        // ====== 步骤 1：母号登录（按需生成母号专属 Sticky IP，全程复用！） ======
        let _ = self
            .db
            .update_mother_state(&mother_id, "running", "login", None, None)
            .await;
        let _ = self
            .db
            .update_run_progress(run_id, "login", "running", None, None, None, false)
            .await;
        self.broadcast_run(run_id);

        let (mut mother_lease, mut mother_http, mut mother_session) = match self
            .acquire_mother_authenticated_session(run_id, &mother_material, &settings, true)
            .await
        {
            Ok(v) => v,
            Err((code, msg)) => {
                let _ = self
                    .db
                    .update_run_progress(run_id, "login", "failed", None, Some(&code), Some(&msg), true)
                    .await;
                let _ = self
                    .db
                    .update_mother_state(&mother_id, "failed", "login", Some(&code), Some(&msg))
                    .await;
                self.broadcast_run(run_id);
                return;
            }
        };

        let mut proxy_tag = mother_lease.display_tag.clone();

        // ====== 步骤 2：发现空间 & 换取空间 Token & 核对 Owner 与剩余空位 ======
        let _ = self
            .db
            .update_mother_state(&mother_id, "running", "discover", None, None)
            .await;
        let _ = self
            .db
            .update_run_progress(run_id, "discover", "running", Some(&proxy_tag), None, None, false)
            .await;
        self.broadcast_run(run_id);

        let first_discover = self
            .resolve_target_workspace(
                run_id,
                &run,
                &mother_material,
                &mother_http,
                &mother_session,
                &proxy_tag,
                &settings,
            )
            .await;

        // 若复用缓存 Session 但在发现/读取空间快照时收到 401/session_expired，清除旧缓存并重新走完整的「按需 Sticky 代理 + 账密/2FA 登录 + 风控自动换线重试」链路
        let final_discover = match first_discover {
            Err((ref code, ref msg))
                if matches!(
                    code.as_str(),
                    "session_expired" | "workspace_token_missing" | "workspace_exchange_failed"
                ) =>
            {
                let _ = self.db.clear_mother_session(&mother_id).await;
                self.emit_log(
                    Some(run_id),
                    Some(&mother_id),
                    Some(mother_email.clone()),
                    None,
                    None,
                    "mother",
                    "login",
                    "warn",
                    Some(&proxy_tag),
                    Some(401),
                    None,
                    Some(code),
                    format!(
                        "缓存会话在空间校验阶段失效（{msg}），已清除旧缓存，正在切换全新 Sticky 代理并用账密 + 2FA 自动重登..."
                    ),
                )
                .await;

                // 先释放旧租约再重新申请完整认证会话（内置风控自动换线重试）
                drop(mother_lease);
                match self
                    .acquire_mother_authenticated_session(run_id, &mother_material, &settings, true)
                    .await
                {
                    Ok((fresh_lease, fresh_http, fresh_session)) => {
                        proxy_tag = fresh_lease.display_tag.clone();
                        mother_lease = fresh_lease;
                        mother_http = fresh_http;
                        mother_session = fresh_session;
                        let _ = self
                            .db
                            .update_run_progress(
                                run_id,
                                "discover",
                                "running",
                                Some(&proxy_tag),
                                None,
                                None,
                                false,
                            )
                            .await;
                        self.broadcast_run(run_id);
                        self.resolve_target_workspace(
                            run_id,
                            &run,
                            &mother_material,
                            &mother_http,
                            &mother_session,
                            &proxy_tag,
                            &settings,
                        )
                        .await
                    }
                    Err((relogin_code, relogin_msg)) => {
                        let _ = self
                            .db
                            .update_run_progress(
                                run_id,
                                "login",
                                "failed",
                                None,
                                Some(&relogin_code),
                                Some(&relogin_msg),
                                true,
                            )
                            .await;
                        self.sync_mother_aggregate_status(&mother_id).await;
                        self.broadcast_run(run_id);
                        return;
                    }
                }
            }
            other => other,
        };

        let (workspace_id, workspace_name, access, snapshot) = match final_discover {
            Ok(Some(v)) => v,
            Ok(None) => {
                // 非 Owner / 无空间 / 满席（已在内部标记为 skipped）
                self.sync_mother_aggregate_status(&mother_id).await;
                self.broadcast_run(run_id);
                return;
            }
            Err((code, msg)) => {
                let _ = self
                    .db
                    .update_run_progress(
                        run_id,
                        "discover",
                        "failed",
                        None,
                        Some(&code),
                        Some(&msg),
                        true,
                    )
                    .await;
                self.sync_mother_aggregate_status(&mother_id).await;
                self.broadcast_run(run_id);
                return;
            }
        };

        // 如果本次是「仅批量发现空间 / 同步最新空间信息」模式，到此圆满结束
        if run.run_mode == "discover_only" {
            let bound = self.db.list_run_children(run_id).await.unwrap_or_default();
            let all_bound_owners = !bound.is_empty() && bound.iter().all(|c| c.step == "owner");
            let keep_completed = all_bound_owners && snapshot.remaining_default_seats <= 0;
            self.emit_log(
                Some(run_id),
                Some(&mother_id),
                Some(mother_email.clone()),
                None,
                None,
                "mother",
                "discover",
                "info",
                Some(&proxy_tag),
                Some(200),
                None,
                None,
                format!(
                    "空间同步完成：「{}」，成员 {} 人，席位 {}/{}，暂缓席位 {}{}，剩余可用空位 {}",
                    workspace_name,
                    snapshot.members.len(),
                    snapshot.seat_used,
                    snapshot.seat_limit,
                    snapshot.total_deferred_seats(),
                    if snapshot.held_seats_default > 0 {
                        format!(
                            "（平台暂缓 {} + 待接受 {}）",
                            snapshot.held_seats_default, snapshot.pending_invites_default
                        )
                    } else {
                        String::new()
                    },
                    snapshot.remaining_default_seats
                ),
            )
            .await;
            let _ = self
                .db
                .update_run_progress(
                    run_id,
                    if keep_completed { "done" } else { "discover" },
                    if keep_completed { "completed" } else { "discovered" },
                    None,
                    None,
                    None,
                    true,
                )
                .await;
            self.sync_mother_aggregate_status(&mother_id).await;
            self.broadcast_run(run_id);
            return;
        }

        // ====== 步骤 3：自动锁定空闲子号池 + 批量发送邀请（同一母号 Sticky IP） ======
        let _ = self
            .db
            .update_mother_state(&mother_id, "running", "invite", None, None)
            .await;
        let _ = self
            .db
            .update_run_progress(run_id, "invite", "running", Some(&proxy_tag), None, None, false)
            .await;
        self.broadcast_run(run_id);

        let allocated = if run.seat_mode == "explicit" {
            // 定向导入模式：严格只处理用户在邀请弹窗中明确导入并绑定到本空间的子号，绝不从旧号池乱抓其他子号
            self.db.list_run_children(run_id).await.unwrap_or_default()
        } else {
            // 统计空间里已存在的非母号邮箱（供断点续跑优先认领我们自己的子号）
            let mut existing_ws_emails: Vec<String> = snapshot
                .members
                .iter()
                .filter(|m| m.status == "listed" && !m.email.eq_ignore_ascii_case(&mother_email))
                .map(|m| m.email.clone())
                .collect();
            for inv in &snapshot.invites {
                if !inv.email.eq_ignore_ascii_case(&mother_email) {
                    existing_ws_emails.push(inv.email.clone());
                }
            }

            // 精确计算本空间目标子号数：仅把真正属于我方子号池的可认领邮箱计入名额，绝不把外部陌生人算作我方配额
            let current_bound_count = self
                .db
                .list_run_children(run_id)
                .await
                .map(|v| v.len())
                .unwrap_or(0);
            let claimable_own_count = self
                .db
                .count_claimable_pool_children(run_id, &existing_ws_emails)
                .await
                .unwrap_or(0);
            let capacity_ceiling = current_bound_count
                .saturating_add(claimable_own_count)
                .saturating_add(snapshot.remaining_default_seats.max(0) as usize);
            let target_seats = if run.seat_mode == "fill_all" {
                capacity_ceiling
            } else {
                let desired_cap = if run.target_count > 0 {
                    run.target_count as usize
                } else {
                    settings.default_seats_per_workspace.max(1) as usize
                };
                desired_cap.min(capacity_ceiling)
            };

            match self
                .db
                .allocate_children_for_run(run_id, target_seats, &existing_ws_emails)
                .await
            {
                Ok(list) => list,
                Err(err) => {
                    let msg = format!("从空闲子号池分配子号失败: {err}");
                    self.emit_log(
                        Some(run_id),
                        Some(&mother_id),
                        Some(mother_email.clone()),
                        None,
                        None,
                        "mother",
                        "invite",
                        "error",
                        Some(&proxy_tag),
                        None,
                        None,
                        Some("child_allocation_failed"),
                        &msg,
                    )
                    .await;
                    let _ = self
                        .db
                        .update_run_progress(
                            run_id,
                            "invite",
                            "failed",
                            None,
                            Some("child_allocation_failed"),
                            Some(&msg),
                            true,
                        )
                        .await;
                    self.sync_mother_aggregate_status(&mother_id).await;
                    self.broadcast_run(run_id);
                    return;
                }
            }
        };

        if allocated.is_empty() {
            let msg = if run.seat_mode == "explicit" {
                "当前邀请任务未绑定任何有效子号，请点击「邀请」弹窗导入需要邀请的子号".to_string()
            } else {
                "当前未绑定可邀请的子号，请点击母号行的「邀请」按钮直接导入子号".to_string()
            };
            self.emit_log(
                Some(run_id),
                Some(&mother_id),
                Some(mother_email.clone()),
                None,
                None,
                "mother",
                "invite",
                "warn",
                Some(&proxy_tag),
                None,
                None,
                Some("idle_pool_empty"),
                &msg,
            )
            .await;
            let _ = self
                .db
                .update_run_progress(run_id, "invite", "partial", None, Some("idle_pool_empty"), Some(&msg), true)
                .await;
            self.sync_mother_aggregate_status(&mother_id).await;
            self.broadcast_run(run_id);
            return;
        }

        // 更新实际目标子号数
        let _ = self
            .db
            .update_run_workspace_info(
                run_id,
                &workspace_id,
                &workspace_name,
                "owner",
                Some(snapshot.seat_limit),
                Some(snapshot.seat_used),
                allocated.len() as i64,
            )
            .await;

        self.emit_log(
            Some(run_id),
            Some(&mother_id),
            Some(mother_email.clone()),
            None,
            None,
            "mother",
            "invite",
            "info",
            Some(&proxy_tag),
            None,
            None,
            None,
            format!("已为空间「{}」锁定 {} 个子号，开始发送邀请", workspace_name, allocated.len()),
        )
        .await;
        self.broadcast_run(run_id);

        // 逐个校验状态并发出邀请（同空间顺序发送 + 拟人化随机抖动，避免毫秒级连发触发风控）
        let mut sent_any_invite = false;
        for child in &allocated {
            // 如果已经在快照里是成员，直接快进到 joined / owner
            if let Some(member) = snapshot.find_member_by_email(&child.email) {
                if member.role == "owner" {
                    let _ = self
                        .db
                        .update_run_child(
                            run_id,
                            &child.child_id,
                            "owner",
                            "succeeded",
                            Some(&member.member_id),
                            Some("owner"),
                            None,
                            None,
                            None,
                        )
                        .await;
                    continue;
                }
                let _ = self
                    .db
                    .update_run_child(
                        run_id,
                        &child.child_id,
                        "joined",
                        "pending",
                        Some(&member.member_id),
                        Some(&member.role),
                        None,
                        None,
                        None,
                    )
                    .await;
                continue;
            }

            // 兜底防护：
            // 1. 若历史记录已是「已成 Owner」但现在已不在空间成员表（说明此前被手动移出或封禁），绝不自动重发邀请，直接标记为已移除；
            // 2. 若历史子号本轮处于 failed 状态（未被点击单号重试复位为 pending），同样跳过不误发邀请。
            if child.step == "owner" && child.status == "succeeded" {
                let _ = self
                    .db
                    .mark_run_child_removed_by_email(run_id, &child.email)
                    .await;
                continue;
            }
            if child.status == "failed" {
                continue;
            }

            if snapshot.has_pending_invite(&child.email) || child.step == "invited" {
                let _ = self
                    .db
                    .update_run_child(
                        run_id,
                        &child.child_id,
                        "invited",
                        "pending",
                        None,
                        None,
                        None,
                        None,
                        None,
                    )
                    .await;
                continue;
            }

            if sent_any_invite {
                sleep_human_jitter(900, 1700).await;
            }
            sent_any_invite = true;

            let started = Instant::now();
            let _ = self
                .db
                .update_run_child(
                    run_id,
                    &child.child_id,
                    "assigned",
                    "running",
                    None,
                    None,
                    Some(&proxy_tag),
                    None,
                    None,
                )
                .await;
            self.broadcast_run(run_id);

            match send_workspace_invitation(&mother_http, &access, &child.email, true).await {
                Ok((http_status, existing_member_id)) => {
                    let next_step = if existing_member_id.is_some() { "joined" } else { "invited" };
                    let _ = self
                        .db
                        .update_run_child(
                            run_id,
                            &child.child_id,
                            next_step,
                            "pending",
                            existing_member_id.as_deref(),
                            None,
                            None,
                            None,
                            None,
                        )
                        .await;
                    self.emit_log(
                        Some(run_id),
                        Some(&mother_id),
                        Some(mother_email.clone()),
                        Some(&child.child_id),
                        Some(child.email.clone()),
                        "mother",
                        "invite",
                        "info",
                        Some(&proxy_tag),
                        Some(i64::from(http_status)),
                        Some(started.elapsed().as_millis() as i64),
                        None,
                        format!("邀请子号 {} 已确认", child.email),
                    )
                    .await;
                }
                Err(err) => {
                    let msg = err.to_string();
                    let _ = self
                        .db
                        .update_run_child(
                            run_id,
                            &child.child_id,
                            "assigned",
                            "failed",
                            None,
                            None,
                            None,
                            Some(err.code()),
                            Some(&msg),
                        )
                        .await;
                    self.emit_log(
                        Some(run_id),
                        Some(&mother_id),
                        Some(mother_email.clone()),
                        Some(&child.child_id),
                        Some(child.email.clone()),
                        "mother",
                        "invite",
                        "error",
                        Some(&proxy_tag),
                        err.http_status(),
                        Some(started.elapsed().as_millis() as i64),
                        Some(err.code()),
                        format!("邀请子号 {} 失败: {}", child.email, msg),
                    )
                    .await;
                }
            }
            self.broadcast_run(run_id);
        }

        // ====== 步骤 4：子号各自独立 Sticky IP 并发登录并接受邀请 ======
        let _ = self
            .db
            .update_mother_state(&mother_id, "running", "accept", None, None)
            .await;
        let _ = self
            .db
            .update_run_progress(run_id, "accept", "running", Some(&proxy_tag), None, None, false)
            .await;
        self.broadcast_run(run_id);

        let children_after_invite = self.db.list_run_children(run_id).await.unwrap_or_default();
        let to_accept: Vec<_> = children_after_invite
            .into_iter()
            .filter(|c| matches!(c.step.as_str(), "invited" | "accepting") && c.status != "failed")
            .collect();

        // 若本任务（或全局设置）开启「成 Owner 后顺带自动 Sub2 授权」，则暂留子号刚入群的热 Sticky 代理与登录会话，
        // 紧跟母号授予 Owner 成功后原链路秒级完成 Sub2 授权，零额外代理消耗、不换 IP、不重登。
        let should_auto_sub2 = run.auto_sub2 || settings.auto_sub2_after_owner;
        let hot_child_sessions: Arc<
            Mutex<HashMap<String, (StickyLease, AccountHttp, StoredPersonalSession)>>,
        > = Arc::new(Mutex::new(HashMap::new()));

        if !to_accept.is_empty() {
            let child_conc = settings.child_concurrency.max(1) as usize;
            stream::iter(to_accept.into_iter().enumerate())
                .for_each_concurrent(child_conc, |(idx, child)| {
                    let engine = self.clone();
                    let ws_id = workspace_id.clone();
                    let r_id = run_id.to_string();
                    let m_id = mother_id.clone();
                    let m_email = mother_email.clone();
                    let cfg = settings.clone();
                    let hot_map = if should_auto_sub2 {
                        Some(hot_child_sessions.clone())
                    } else {
                        None
                    };
                    async move {
                        // 并发子号自然错峰启动，避免同毫秒并发冲击同一空间的入群接口
                        if idx > 0 {
                            let base = (idx.min(4) as u64) * 850;
                            sleep_human_jitter(base, base + 650).await;
                        }
                        engine
                            .run_child_accept_flow(
                                &r_id,
                                &m_id,
                                &m_email,
                                &ws_id,
                                &child.child_id,
                                &child.email,
                                &cfg,
                                hot_map,
                            )
                            .await;
                    }
                })
                .await;

            // 母号用自己同一 Sticky IP 回读成员表，确认各子号的 platform_member_id 与入群事实
            self.reconcile_joined_members(
                run_id,
                &mother_id,
                &mother_email,
                &mother_http,
                &access,
                &proxy_tag,
            )
            .await;
        }

        // ====== 步骤 5：母号复用同一 Sticky IP 为全部已入群子号授予所有者权限 ======
        let _ = self
            .db
            .update_mother_state(&mother_id, "running", "grant_owner", None, None)
            .await;
        let _ = self
            .db
            .update_run_progress(
                run_id,
                "grant_owner",
                "running",
                Some(&proxy_tag),
                None,
                None,
                false,
            )
            .await;
        self.broadcast_run(run_id);

        let mut children_for_owner = self.db.list_run_children(run_id).await.unwrap_or_default();
        // 兜底核对：若有已入群但缺少 platform_member_id 的子号，先补拉一次成员表
        let needs_member_id = children_for_owner.iter().any(|c| {
            c.step == "joined"
                && c.status != "failed"
                && c.platform_member_id.as_deref().unwrap_or("").is_empty()
        });
        if needs_member_id {
            self.reconcile_joined_members(
                run_id,
                &mother_id,
                &mother_email,
                &mother_http,
                &access,
                &proxy_tag,
            )
            .await;
            children_for_owner = self.db.list_run_children(run_id).await.unwrap_or_default();
        }
        let mut granted_any_owner = false;
        for child in &children_for_owner {
            if child.step != "joined" || child.status == "failed" {
                continue;
            }
            if granted_any_owner {
                sleep_human_jitter(800, 1500).await;
            }
            granted_any_owner = true;
            let Some(member_id) = child.platform_member_id.as_deref().filter(|s| !s.is_empty()) else {
                let msg = "尚未从成员表核对到该子号的 Member ID，请重试同步".to_string();
                let _ = self
                    .db
                    .update_run_child(
                        run_id,
                        &child.child_id,
                        "joined",
                        "failed",
                        None,
                        None,
                        None,
                        Some("member_id_missing"),
                        Some(&msg),
                    )
                    .await;
                continue;
            };

            let started = Instant::now();
            let _ = self
                .db
                .update_run_child(
                    run_id,
                    &child.child_id,
                    "joined",
                    "running",
                    Some(member_id),
                    None,
                    Some(&proxy_tag),
                    None,
                    None,
                )
                .await;
            self.broadcast_run(run_id);

            match grant_workspace_owner(&mother_http, &access, member_id, &child.email).await {
                Ok(http_status) => {
                    let _ = self
                        .db
                        .update_run_child(
                            run_id,
                            &child.child_id,
                            "owner",
                            "succeeded",
                            Some(member_id),
                            Some("owner"),
                            None,
                            None,
                            None,
                        )
                        .await;
                    self.emit_log(
                        Some(run_id),
                        Some(&mother_id),
                        Some(mother_email.clone()),
                        Some(&child.child_id),
                        Some(child.email.clone()),
                        "mother",
                        "grant_owner",
                        "info",
                        Some(&proxy_tag),
                        Some(i64::from(http_status)),
                        Some(started.elapsed().as_millis() as i64),
                        None,
                        format!("子号 {} 已成功授予所有者权限（Owner 已回读确认）", child.email),
                    )
                    .await;
                }
                Err(err) => {
                    let msg = err.to_string();
                    let _ = self
                        .db
                        .update_run_child(
                            run_id,
                            &child.child_id,
                            "joined",
                            "failed",
                            Some(member_id),
                            None,
                            None,
                            Some(err.code()),
                            Some(&msg),
                        )
                        .await;
                    self.emit_log(
                        Some(run_id),
                        Some(&mother_id),
                        Some(mother_email.clone()),
                        Some(&child.child_id),
                        Some(child.email.clone()),
                        "mother",
                        "grant_owner",
                        "error",
                        Some(&proxy_tag),
                        err.http_status(),
                        Some(started.elapsed().as_millis() as i64),
                        Some(err.code()),
                        format!("授予子号 {} 所有者权限失败: {}", child.email, msg),
                    )
                    .await;
                }
            }
            self.broadcast_run(run_id);
        }

        // ====== 步骤 5b（可选一条龙）：成 Owner 后直接复用同代理热会话完成 Sub2API 授权入库 ======
        let final_children = self.db.list_run_children(run_id).await.unwrap_or_default();
        if should_auto_sub2 {
            let owner_children: Vec<_> = final_children
                .iter()
                .filter(|c| c.step == "owner" && c.status == "succeeded")
                .cloned()
                .collect();
            let mut hot_tasks = Vec::new();
            let mut fallback_ids = Vec::new();
            {
                let mut map = hot_child_sessions.lock().unwrap();
                for oc in owner_children {
                    if let Some((lease, http, sess)) = map.remove(&oc.child_id) {
                        hot_tasks.push((oc.child_id, oc.email, lease, http, sess));
                    } else if !oc.has_sub2_json {
                        fallback_ids.push(oc.child_id);
                    }
                }
                // 清理未成 Owner 的剩余热租约，立刻释放代理
                map.clear();
            }

            if !hot_tasks.is_empty() {
                let child_conc = settings.child_concurrency.clamp(1, 10) as usize;
                stream::iter(hot_tasks)
                    .for_each_concurrent(child_conc, |(cid, cemail, lease, http, sess)| {
                        let eng = self.clone();
                        let rid = run_id.to_string();
                        let mid = mother_id.clone();
                        let memail = mother_email.clone();
                        let ws_id = workspace_id.clone();
                        async move {
                            eng.run_hot_child_sub2_after_owner(
                                cid, cemail, rid, mid, memail, ws_id, lease, http, sess,
                            )
                            .await;
                        }
                    })
                    .await;
            }
            if !fallback_ids.is_empty() {
                let _ = self
                    .trigger_children_sub2_auth(
                        fallback_ids,
                        Some(run_id.to_string()),
                        Some(workspace_id.clone()),
                        "auto".to_string(),
                    )
                    .await;
            }
        } else {
            hot_child_sessions.lock().unwrap().clear();
        }

        // ====== 汇总最终状态并回读最新席位占用（复用同一母号 Sticky IP，避免完成后席位仍显示邀请前旧数字） ======
        let owner_cnt = final_children.iter().filter(|c| c.step == "owner").count();
        let total_cnt = final_children.len();

        if let Ok(latest_snap) = read_workspace_snapshot(&mother_http, &access).await {
            let _ = self
                .db
                .update_run_workspace_info(
                    run_id,
                    &workspace_id,
                    &workspace_name,
                    "owner",
                    Some(latest_snap.seat_limit),
                    Some(latest_snap.seat_used),
                    total_cnt as i64,
                )
                .await;
            let _ = self
                .db
                .save_run_snapshot(run_id, &to_snapshot_cache(&latest_snap))
                .await;
        }

        let (final_step, final_status, final_code, final_msg) = if total_cnt > 0 && owner_cnt == total_cnt {
            (
                "done",
                "completed",
                None,
                None,
            )
        } else if owner_cnt > 0 {
            (
                "grant_owner",
                "partial",
                Some("partial_children_completed"),
                Some(format!("已完成 {owner_cnt}/{total_cnt} 个所有者，其余子号待处理")),
            )
        } else {
            (
                "grant_owner",
                "failed",
                Some("no_owner_completed"),
                Some("本轮尚无子号成功设为所有者，请查看子号错误日志".to_string()),
            )
        };

        let _ = self
            .db
            .update_run_progress(
                run_id,
                final_step,
                final_status,
                None,
                final_code,
                final_msg.as_deref(),
                true,
            )
            .await;

        self.emit_log(
            Some(run_id),
            Some(&mother_id),
            Some(mother_email),
            None,
            None,
            "mother",
            "done",
            if final_status == "completed" { "info" } else { "warn" },
            Some(&proxy_tag),
            None,
            None,
            final_code,
            format!(
                "空间「{}」本轮流水线结束：所有者 {}/{}（母号代理已释放）",
                workspace_name, owner_cnt, total_cnt
            ),
        )
        .await;

        self.sync_mother_aggregate_status(&mother_id).await;
        self.broadcast_run(run_id);
        drop(mother_lease);
    }

    /// 获取已登录的母号会话与专属 Sticky 代理链路（遇 CF 盾 / 超时自动换全新 Sticky IP 重试）。
    /// `mutate_run_status`: 仅在正式流水线 `execute_run` 传 `true`；成员移除/改角色/撤回邀请等管理写操作传 `false`，
    /// 绝不覆写 `workspace_runs.status = 'running'` 导致空间被误锁。
    async fn acquire_mother_authenticated_session(
        &self,
        run_id: &str,
        material: &AccountMaterial,
        settings: &AppSettings,
        mutate_run_status: bool,
    ) -> Result<(StickyLease, AccountHttp, StoredPersonalSession), (String, String)> {
        let max_attempts = (settings.proxy_max_retries.max(0) as usize) + 1;
        let bound_proxy = self
            .db
            .get_mother_bound_proxy(&material.id)
            .await
            .ok()
            .flatten();
        let mut last_err = ("login_failed".to_string(), "母号登录失败".to_string());

        for attempt in 1..=max_attempts {
            let started = Instant::now();
            let lease = match self
                .proxy
                .acquire_for_account_with_options(
                    "mother",
                    &material.email,
                    Some(run_id),
                    attempt - 1,
                    bound_proxy.as_deref(),
                )
                .await
            {
                Ok(l) => l,
                Err(err) => {
                    self.emit_log(
                        Some(run_id),
                        Some(&material.id),
                        Some(material.email.clone()),
                        None,
                        None,
                        "proxy",
                        "login",
                        "error",
                        None,
                        None,
                        Some(started.elapsed().as_millis() as i64),
                        Some("proxy_acquire_failed"),
                        format!("按需生成母号代理失败 ({attempt}/{max_attempts}): {err}"),
                    )
                    .await;
                    last_err = ("proxy_acquire_failed".into(), err.clone());
                    if err.contains("认证") || err.contains("HTTP 407") {
                        break;
                    }
                    continue;
                }
            };

            let proxy_tag = lease.display_tag.clone();
            if mutate_run_status {
                let _ = self
                    .db
                    .update_run_progress(
                        run_id,
                        "login",
                        "running",
                        Some(&proxy_tag),
                        None,
                        None,
                        false,
                    )
                    .await;
                self.broadcast_run(run_id);
            }

            let http = match AccountHttp::new(&lease) {
                Ok(h) => h,
                Err(err) => {
                    last_err = (err.code().into(), err.to_string());
                    continue;
                }
            };
            let is_fixed_route = matches!(lease.mode.as_str(), "direct" | "local_proxy");

            // 1. 优先直接复用 SQLite 中尚未过期的母号缓存 Session（0 额外网络往返、免重复登录；仅在真正收到平台 401 时才自动重登）
            if let Ok(Some(cached)) = self.db.get_mother_session(&material.id).await {
                http.seed_session_cookies(&cached);
                self.emit_log(
                    Some(run_id),
                    Some(&material.id),
                    Some(material.email.clone()),
                    None,
                    None,
                    "mother",
                    "login",
                    "info",
                    Some(&proxy_tag),
                    None,
                    Some(started.elapsed().as_millis() as i64),
                    None,
                    "已直接复用数据库保存的母号有效登录会话（免重复登录）",
                )
                .await;
                return Ok((lease, http, cached));
            }

            // 2. 无有效缓存或缓存已失效时，纯协议执行母号登录（母号优先密码+2FA，如遇平台二验邮箱则自动通过取件 URL 接码）
            match login_personal(&http, material, LoginPreference::PasswordFirstWithEmailFallback)
                .await
            {
                Ok(outcome) => {
                    let _ = self
                        .db
                        .save_mother_session(&material.id, &outcome.session)
                        .await;
                    self.emit_log(
                        Some(run_id),
                        Some(&material.id),
                        Some(material.email.clone()),
                        None,
                        None,
                        "mother",
                        "login",
                        "info",
                        Some(&proxy_tag),
                        Some(200),
                        Some(started.elapsed().as_millis() as i64),
                        None,
                        format!(
                            "母号纯协议登录成功（方式：{}），登录会话已加密存入数据库供后续免重登复用",
                            outcome.method_label
                        ),
                    )
                    .await;
                    return Ok((lease, http, outcome.session));
                }
                Err(err) => {
                    let msg = err.to_string();
                    let will_retry = err.should_rotate_proxy() && attempt < max_attempts;
                    let retry_hint = if is_fixed_route {
                        "当前为固定直连通道，退避后重试（如持续遇盾建议切换 v2rayN 节点）"
                    } else {
                        "自动更换新 Sticky IP 重试"
                    };
                    self.emit_log(
                        Some(run_id),
                        Some(&material.id),
                        Some(material.email.clone()),
                        None,
                        None,
                        if err.should_rotate_proxy() { "proxy" } else { "mother" },
                        "login",
                        if will_retry { "warn" } else { "error" },
                        Some(&proxy_tag),
                        err.http_status(),
                        Some(started.elapsed().as_millis() as i64),
                        Some(err.code()),
                        if will_retry {
                            format!(
                                "母号登录遇风控/网络异常（{msg}），{retry_hint} ({}/{max_attempts})",
                                attempt + 1
                            )
                        } else {
                            format!("母号登录失败: {msg}")
                        },
                    )
                    .await;
                    last_err = (err.code().into(), msg);
                    if !will_retry {
                        break;
                    }
                    sleep_retry_backoff(attempt, is_fixed_route).await;
                }
            }
        }

        Err(last_err)
    }

    /// 发现母号空间，筛选 Owner 空间；多空间时自动拆分独立兄弟任务，最终换取本任务目标空间的 WorkspaceAccess + 快照。
    #[allow(clippy::too_many_arguments)]
    async fn resolve_target_workspace(
        &self,
        run_id: &str,
        run: &WorkspaceRunView,
        material: &AccountMaterial,
        http: &AccountHttp,
        session: &StoredPersonalSession,
        proxy_tag: &str,
        settings: &AppSettings,
    ) -> Result<Option<(String, String, WorkspaceAccess, crate::protocol::workspace::WorkspaceSnapshot)>, (String, String)> {
        let started = Instant::now();

        let (ws_id, ws_name) = if let (Some(existing_id), Some(existing_name)) = (
            run.platform_workspace_id.as_deref(),
            run.workspace_name.as_deref(),
        ) {
            (existing_id.to_string(), existing_name.to_string())
        } else {
            let discovered: Vec<DiscoveredWorkspace> = match discover_workspaces(http, session).await {
                Ok(list) => list,
                Err(err) => {
                    let msg = err.to_string();
                    self.emit_log(
                        Some(run_id),
                        Some(&material.id),
                        Some(material.email.clone()),
                        None,
                        None,
                        "mother",
                        "discover",
                        "error",
                        Some(proxy_tag),
                        err.http_status(),
                        Some(started.elapsed().as_millis() as i64),
                        Some(err.code()),
                        format!("发现空间失败: {msg}"),
                    )
                    .await;
                    return Err((err.code().into(), msg));
                }
            };

            if discovered.is_empty() {
                let msg = "未发现任何 Team / Business 空间，已自动跳过".to_string();
                self.emit_log(
                    Some(run_id),
                    Some(&material.id),
                    Some(material.email.clone()),
                    None,
                    None,
                    "mother",
                    "discover",
                    "warn",
                    Some(proxy_tag),
                    Some(200),
                    Some(started.elapsed().as_millis() as i64),
                    Some("no_workspace"),
                    &msg,
                )
                .await;
                let _ = self
                    .db
                    .update_run_progress(run_id, "discover", "skipped", None, Some("no_workspace"), Some(&msg), true)
                    .await;
                return Ok(None);
            }

            // 筛选出所有非明确非 Owner 的候选空间（unknown 角色在换取空间读取成员表后再二次精确核对）
            let manageable: Vec<&DiscoveredWorkspace> = discovered
                .iter()
                .filter(|w| w.role == "owner" || w.role == "unknown")
                .collect();

            if manageable.is_empty() {
                let first = &discovered[0];
                let msg = format!(
                    "母号在发现的 {} 个空间中均非所有者（如「{}」为 {}），已跳过",
                    discovered.len(),
                    first.name,
                    first.role
                );
                let _ = self
                    .db
                    .update_run_workspace_info(
                        run_id,
                        &first.platform_id,
                        &first.name,
                        &first.role,
                        None,
                        None,
                        0,
                    )
                    .await;
                self.emit_log(
                    Some(run_id),
                    Some(&material.id),
                    Some(material.email.clone()),
                    None,
                    None,
                    "mother",
                    "discover",
                    "warn",
                    Some(proxy_tag),
                    Some(200),
                    Some(started.elapsed().as_millis() as i64),
                    Some("not_owner"),
                    &msg,
                )
                .await;
                let _ = self
                    .db
                    .update_run_progress(run_id, "discover", "skipped", None, Some("not_owner"), Some(&msg), true)
                    .await;
                return Ok(None);
            }

            // 若有多个可管理空间，自动为第 2 个及以后的空间拆分出独立流水线入队并挂载到同一活跃批次
            for extra in manageable.iter().skip(1) {
                let sibling_target = if run.target_count > 0 {
                    run.target_count
                } else {
                    settings.default_seats_per_workspace
                };
                let _ = self
                    .db
                    .create_sibling_workspace_run(
                        run_id,
                        &material.id,
                        &extra.platform_id,
                        &extra.name,
                        &extra.role,
                        sibling_target,
                        &run.seat_mode,
                        &run.run_mode,
                    )
                    .await;
            }
            if manageable.len() > 1 {
                self.notify.notify_one();
            }

            (manageable[0].platform_id.clone(), manageable[0].name.clone())
        };

        // 优先直接复用 SQLite 中尚未过期的空间操作凭据（免去一次换 Token 请求）；若遇 401 再自动刷新
        let cached_ws_access = self
            .db
            .get_run_workspace_access(run_id, &ws_id)
            .await
            .ok()
            .flatten();
        let used_cached_ws_access = cached_ws_access.is_some();
        let mut access = match cached_ws_access {
            Some(cached) => {
                http.seed_session_cookies(session);
                cached
            }
            None => match exchange_workspace_token(http, session, &ws_id).await {
                Ok(a) => {
                    let _ = self.db.save_run_workspace_access(run_id, &a).await;
                    a
                }
                Err(err) => {
                    let msg = err.to_string();
                    self.emit_log(
                        Some(run_id),
                        Some(&material.id),
                        Some(material.email.clone()),
                        None,
                        None,
                        "mother",
                        "discover",
                        "error",
                        Some(proxy_tag),
                        err.http_status(),
                        Some(started.elapsed().as_millis() as i64),
                        Some(err.code()),
                        format!("换取空间「{ws_name}」Token 失败: {msg}"),
                    )
                    .await;
                    return Err((err.code().to_string(), msg));
                }
            },
        };

        let snapshot = match read_workspace_snapshot(http, &access).await {
            Ok(s) => s,
            Err(ProtocolError::SessionExpired) if used_cached_ws_access => {
                // 缓存空间 Token 提前过期：清空并用缓存的母号个人会话重新换一次空间 Token（仍无需重登母号）
                let _ = self.db.clear_run_workspace_access(run_id).await;
                access = match exchange_workspace_token(http, session, &ws_id).await {
                    Ok(a) => {
                        let _ = self.db.save_run_workspace_access(run_id, &a).await;
                        a
                    }
                    Err(err) => {
                        return Err((err.code().to_string(), err.to_string()));
                    }
                };
                match read_workspace_snapshot(http, &access).await {
                    Ok(s) => s,
                    Err(err) => {
                        let msg = err.to_string();
                        self.emit_log(
                            Some(run_id),
                            Some(&material.id),
                            Some(material.email.clone()),
                            None,
                            None,
                            "mother",
                            "discover",
                            "error",
                            Some(proxy_tag),
                            err.http_status(),
                            Some(started.elapsed().as_millis() as i64),
                            Some(err.code()),
                            format!("读取空间「{ws_name}」成员与席位快照失败: {msg}"),
                        )
                        .await;
                        return Err((err.code().to_string(), msg));
                    }
                }
            }
            Err(err) => {
                let msg = err.to_string();
                self.emit_log(
                    Some(run_id),
                    Some(&material.id),
                    Some(material.email.clone()),
                    None,
                    None,
                    "mother",
                    "discover",
                    "error",
                    Some(proxy_tag),
                    err.http_status(),
                    Some(started.elapsed().as_millis() as i64),
                    Some(err.code()),
                    format!("读取空间「{ws_name}」成员与席位快照失败: {msg}"),
                )
                .await;
                return Err((err.code().to_string(), msg));
            }
        };

        let confirmed_role = snapshot.member_role_for_email(&material.email);
        let preserved_target = if run.target_count > 0 {
            run.target_count
        } else {
            settings.default_seats_per_workspace
        };
        let _ = self
            .db
            .update_run_workspace_info(
                run_id,
                &ws_id,
                &ws_name,
                &confirmed_role,
                Some(snapshot.seat_limit),
                Some(snapshot.seat_used),
                preserved_target,
            )
            .await;
        let _ = self
            .db
            .save_run_snapshot(run_id, &to_snapshot_cache(&snapshot))
            .await;

        if confirmed_role != "owner" {
            let msg = format!(
                "空间「{}」成员表核对母号角色为 {}（非所有者），无法授予子号所有者权限，已跳过",
                ws_name, confirmed_role
            );
            self.emit_log(
                Some(run_id),
                Some(&material.id),
                Some(material.email.clone()),
                None,
                None,
                "mother",
                "discover",
                "warn",
                Some(proxy_tag),
                Some(200),
                Some(started.elapsed().as_millis() as i64),
                Some("not_owner"),
                &msg,
            )
            .await;
            let _ = self
                .db
                .update_run_progress(run_id, "discover", "skipped", None, Some("not_owner"), Some(&msg), true)
                .await;
            return Ok(None);
        }

        if !snapshot.subscription_active {
            let msg = format!("空间「{}」订阅状态异常或欠费，已跳过", ws_name);
            self.emit_log(
                Some(run_id),
                Some(&material.id),
                Some(material.email.clone()),
                None,
                None,
                "mother",
                "discover",
                "warn",
                Some(proxy_tag),
                Some(200),
                Some(started.elapsed().as_millis() as i64),
                Some("subscription_inactive"),
                &msg,
            )
            .await;
            let _ = self
                .db
                .update_run_progress(
                    run_id,
                    "discover",
                    "skipped",
                    None,
                    Some("subscription_inactive"),
                    Some(&msg),
                    true,
                )
                .await;
            return Ok(None);
        }

        let existing_bound = self.db.list_run_children(run_id).await.unwrap_or_default();
        let mut ws_non_mother_emails: Vec<String> = snapshot
            .members
            .iter()
            .filter(|m| m.status == "listed" && !m.email.eq_ignore_ascii_case(&material.email))
            .map(|m| m.email.clone())
            .collect();
        for inv in &snapshot.invites {
            if !inv.email.eq_ignore_ascii_case(&material.email) {
                ws_non_mother_emails.push(inv.email.clone());
            }
        }
        let claimable_own = self
            .db
            .count_claimable_pool_children(run_id, &ws_non_mother_emails)
            .await
            .unwrap_or(0);
        if run.run_mode != "discover_only"
            && snapshot.remaining_default_seats <= 0
            && existing_bound.is_empty()
            && claimable_own == 0
        {
            let msg = format!(
                "空间「{}」无可用空位（在籍 {}/{}，暂缓席位 {}{}，可用 0），已跳过",
                ws_name,
                snapshot.seat_used,
                snapshot.seat_limit,
                snapshot.total_deferred_seats(),
                if snapshot.held_seats_default > 0 {
                    format!(
                        "：平台暂缓 {} + 待接受 {}",
                        snapshot.held_seats_default, snapshot.pending_invites_default
                    )
                } else {
                    String::new()
                }
            );
            self.emit_log(
                Some(run_id),
                Some(&material.id),
                Some(material.email.clone()),
                None,
                None,
                "mother",
                "discover",
                "warn",
                Some(proxy_tag),
                Some(200),
                Some(started.elapsed().as_millis() as i64),
                Some("workspace_full"),
                &msg,
            )
            .await;
            let _ = self
                .db
                .update_run_progress(run_id, "discover", "skipped", None, Some("workspace_full"), Some(&msg), true)
                .await;
            return Ok(None);
        }

        self.emit_log(
            Some(run_id),
            Some(&material.id),
            Some(material.email.clone()),
            None,
            None,
            "mother",
            "discover",
            "info",
            Some(proxy_tag),
            Some(200),
            Some(started.elapsed().as_millis() as i64),
            None,
            format!(
                "发现空间「{}」（母号=Owner），席位 {}/{}，暂缓席位 {}{}，剩余可分配空位 {}",
                ws_name,
                snapshot.seat_used,
                snapshot.seat_limit,
                snapshot.total_deferred_seats(),
                if snapshot.held_seats_default > 0 {
                    format!(
                        "（平台暂缓 {} + 待接受 {}）",
                        snapshot.held_seats_default, snapshot.pending_invites_default
                    )
                } else {
                    String::new()
                },
                snapshot.remaining_default_seats
            ),
        )
        .await;

        Ok(Some((ws_id, ws_name, access, snapshot)))
    }

    /// 单个子号入群子流程（独立按需 Sticky IP，登录 + /invites/request + /invites/accept，失败仅隔离此子号）。
    /// 当 `hot_sessions` 为 `Some` 时，入群成功后暂留同一条 Sticky 代理与热会话供成 Owner 后原链路直出 Sub2 JSON。
    #[allow(clippy::too_many_arguments)]
    async fn run_child_accept_flow(
        &self,
        run_id: &str,
        mother_id: &str,
        mother_email: &str,
        workspace_id: &str,
        child_id: &str,
        child_email: &str,
        settings: &AppSettings,
        hot_sessions: Option<
            Arc<Mutex<HashMap<String, (StickyLease, AccountHttp, StoredPersonalSession)>>>,
        >,
    ) {
        let Ok(material) = self.db.get_child_material(child_id).await else {
            return;
        };

        let max_attempts = (settings.proxy_max_retries.max(0) as usize) + 1;
        let mut last_err = ("accept_failed".to_string(), "子号接受邀请失败".to_string());

        for attempt in 1..=max_attempts {
            let started = Instant::now();
            let lease = match self
                .proxy
                .acquire_for_account("child", child_email, Some(run_id))
                .await
            {
                Ok(l) => l,
                Err(err) => {
                    self.emit_log(
                        Some(run_id),
                        Some(mother_id),
                        Some(mother_email.to_string()),
                        Some(child_id),
                        Some(child_email.to_string()),
                        "proxy",
                        "accept",
                        "error",
                        None,
                        None,
                        Some(started.elapsed().as_millis() as i64),
                        Some("proxy_acquire_failed"),
                        format!("子号 {} 按需生成独立代理失败 ({attempt}/{max_attempts}): {err}", child_email),
                    )
                    .await;
                    last_err = ("proxy_acquire_failed".into(), err.clone());
                    if err.contains("认证") || err.contains("HTTP 407") {
                        break;
                    }
                    continue;
                }
            };

            let proxy_tag = lease.display_tag.clone();
            let _ = self
                .db
                .update_run_child(
                    run_id,
                    child_id,
                    "accepting",
                    "running",
                    None,
                    None,
                    Some(&proxy_tag),
                    None,
                    None,
                )
                .await;
            self.broadcast_run(run_id);

            let mut http = match AccountHttp::new(&lease) {
                Ok(h) => h,
                Err(err) => {
                    last_err = (err.code().into(), err.to_string());
                    continue;
                }
            };
            let is_fixed_route = lease.mode == "direct";

            // 1. 优先直接复用 SQLite 中尚未过期的子号登录会话（0 额外验证请求，仅当接受邀请收到 401 时自动清缓存重登）
            let cached_session = self.db.get_child_session(child_id).await.ok().flatten();
            let used_cached_session = cached_session.is_some();
            if let Some(ref s) = cached_session {
                http.seed_session_cookies(s);
            }

            let mut login_method = String::from("复用数据库缓存会话");
            let personal_session = match cached_session {
                Some(s) => s,
                None => match login_personal(&http, &material, LoginPreference::EmailOtpFirst).await {
                    Ok(outcome) => {
                        login_method = outcome.method_label;
                        let _ = self.db.save_child_session(child_id, &outcome.session).await;
                        outcome.session
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let will_retry = err.should_rotate_proxy() && attempt < max_attempts;
                        if matches!(
                            err,
                            ProtocolError::InvalidCredentials { .. }
                                | ProtocolError::NeedsTotp
                                | ProtocolError::PhoneVerificationRequired
                        ) {
                            let _ = self.db.update_child_pool_status(child_id, "invalid").await;
                        }
                        self.emit_log(
                            Some(run_id),
                            Some(mother_id),
                            Some(mother_email.to_string()),
                            Some(child_id),
                            Some(child_email.to_string()),
                            if err.should_rotate_proxy() { "proxy" } else { "child" },
                            "accept",
                            if will_retry { "warn" } else { "error" },
                            Some(&proxy_tag),
                            err.http_status(),
                            Some(started.elapsed().as_millis() as i64),
                            Some(err.code()),
                            if will_retry {
                                format!("子号 {} 登录遇 {msg}，更换独立 Sticky IP 重试 ({}/{max_attempts})", child_email, attempt + 1)
                            } else {
                                format!("子号 {} 登录失败: {msg}", child_email)
                            },
                        )
                        .await;
                        last_err = (err.code().into(), msg);
                        if will_retry {
                            sleep_retry_backoff(attempt, is_fixed_route).await;
                            continue;
                        }
                        break;
                    }
                },
            };

            // 2. 用子号同一条 Sticky IP 直接执行 /invites/accept 接受正式邀请（避免 /invites/request 触发待审批状态）
            match accept_workspace_invitation(&http, &personal_session, workspace_id).await {
                Ok(acc_code) => {
                    self.emit_log(
                        Some(run_id),
                        Some(mother_id),
                        Some(mother_email.to_string()),
                        Some(child_id),
                        Some(child_email.to_string()),
                        "child",
                        "accept",
                        "info",
                        Some(&proxy_tag),
                        Some(i64::from(acc_code)),
                        Some(started.elapsed().as_millis() as i64),
                        None,
                        format!(
                            "子号 {}（登录：{}）已接受邀请(HTTP {})，等待母号成员表核对",
                            child_email, login_method, acc_code
                        ),
                    )
                    .await;
                    let _ = self
                        .db
                        .update_run_child(
                            run_id,
                            child_id,
                            "accepting",
                            "pending",
                            None,
                            None,
                            None,
                            None,
                            None,
                        )
                        .await;
                    self.broadcast_run(run_id);
                    if let Some(ref map) = hot_sessions {
                        map.lock()
                            .unwrap()
                            .insert(child_id.to_string(), (lease, http, personal_session));
                    }
                    return;
                }
                Err(ProtocolError::SessionExpired) if used_cached_session => {
                    // 缓存会话刚失效：当场清空缓存并重建干净 CookieJar，使用同一 Sticky IP 重走子号邮箱验证码登录再试
                    let _ = self.db.clear_child_session(child_id).await;
                    if let Ok(clean_http) = AccountHttp::new(&lease) {
                        http = clean_http;
                    }
                    if let Ok(fresh) =
                        login_personal(&http, &material, LoginPreference::EmailOtpFirst).await
                    {
                        let _ = self.db.save_child_session(child_id, &fresh.session).await;
                        if let Ok(acc_code) =
                            accept_workspace_invitation(&http, &fresh.session, workspace_id).await
                        {
                            self.emit_log(
                                Some(run_id),
                                Some(mother_id),
                                Some(mother_email.to_string()),
                                Some(child_id),
                                Some(child_email.to_string()),
                                "child",
                                "accept",
                                "info",
                                Some(&proxy_tag),
                                Some(i64::from(acc_code)),
                                Some(started.elapsed().as_millis() as i64),
                                None,
                                format!(
                                    "子号 {}（重登：{}）已接受邀请(HTTP {})，等待母号成员表核对",
                                    child_email, fresh.method_label, acc_code
                                ),
                            )
                            .await;
                            let _ = self
                                .db
                                .update_run_child(
                                    run_id,
                                    child_id,
                                    "accepting",
                                    "pending",
                                    None,
                                    None,
                                    None,
                                    None,
                                    None,
                                )
                                .await;
                            self.broadcast_run(run_id);
                            if let Some(ref map) = hot_sessions {
                                map.lock()
                                    .unwrap()
                                    .insert(child_id.to_string(), (lease, http, fresh.session));
                            }
                            return;
                        }
                    }
                    last_err = (
                        "session_expired".into(),
                        "子号会话失效，重新登录后接受邀请仍未通过".into(),
                    );
                    break;
                }
                Err(err) => {
                    let msg = err.to_string();
                    let will_retry = err.should_rotate_proxy() && attempt < max_attempts;
                    self.emit_log(
                        Some(run_id),
                        Some(mother_id),
                        Some(mother_email.to_string()),
                        Some(child_id),
                        Some(child_email.to_string()),
                        "child",
                        "accept",
                        if will_retry { "warn" } else { "error" },
                        Some(&proxy_tag),
                        err.http_status(),
                        Some(started.elapsed().as_millis() as i64),
                        Some(err.code()),
                        format!("子号 {} 接受邀请异常: {msg}", child_email),
                    )
                    .await;
                    last_err = (err.code().into(), msg);
                    if !will_retry {
                        break;
                    }
                    sleep_retry_backoff(attempt, is_fixed_route).await;
                }
            }
        }

        let _ = self
            .db
            .update_run_child(
                run_id,
                child_id,
                "accepting",
                "failed",
                None,
                None,
                None,
                Some(&last_err.0),
                Some(&last_err.1),
            )
            .await;
        self.broadcast_run(run_id);
    }

    /// 母号复用自己 Sticky 代理回读成员列表，为所有刚刚接受邀请的子号确认入群并记录 platform_member_id。
    async fn reconcile_joined_members(
        &self,
        run_id: &str,
        mother_id: &str,
        mother_email: &str,
        http: &AccountHttp,
        access: &WorkspaceAccess,
        proxy_tag: &str,
    ) {
        for attempt in 0..4 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            let Ok(members) = read_workspace_members(http, access).await else {
                continue;
            };
            let current_children = self.db.list_run_children(run_id).await.unwrap_or_default();
            let mut still_waiting = 0usize;

            for child in &current_children {
                if child.step == "owner" || child.status == "failed" {
                    continue;
                }
                if let Some(m) = members
                    .iter()
                    .find(|m| m.status == "listed" && m.email.eq_ignore_ascii_case(&child.email))
                {
                    let (step, status) = if m.role == "owner" {
                        ("owner", "succeeded")
                    } else {
                        ("joined", "pending")
                    };
                    let _ = self
                        .db
                        .update_run_child(
                            run_id,
                            &child.child_id,
                            step,
                            status,
                            Some(&m.member_id),
                            Some(&m.role),
                            None,
                            None,
                            None,
                        )
                        .await;
                } else if child.step == "accepting" {
                    still_waiting += 1;
                }
            }

            self.broadcast_run(run_id);
            if still_waiting == 0 {
                break;
            }
        }

        // 多次核对后仍未出现在成员表里的 accepting 子号，明确标记为未确认方便单点重试
        let after = self.db.list_run_children(run_id).await.unwrap_or_default();
        for child in &after {
            if child.step == "accepting" && child.status != "failed" {
                let msg = "已发送接受邀请，但母号多次回读成员表仍未查到该成员，可稍后单号重试".to_string();
                let _ = self
                    .db
                    .update_run_child(
                        run_id,
                        &child.child_id,
                        "accepting",
                        "failed",
                        None,
                        None,
                        None,
                        Some("join_unconfirmed"),
                        Some(&msg),
                    )
                    .await;
                self.emit_log(
                    Some(run_id),
                    Some(mother_id),
                    Some(mother_email.to_string()),
                    Some(&child.child_id),
                    Some(child.email.clone()),
                    "mother",
                    "accept",
                    "warn",
                    Some(proxy_tag),
                    None,
                    None,
                    Some("join_unconfirmed"),
                    &msg,
                )
                .await;
            }
        }
        self.broadcast_run(run_id);
    }

    async fn sync_mother_aggregate_status(&self, mother_id: &str) {
        let mine = self
            .db
            .list_mother_run_summaries(mother_id)
            .await
            .unwrap_or_default();
        if mine.is_empty() {
            return;
        }

        let (status, step, err_code, err_msg) =
            if mine.iter().any(|(st, _, _, _)| st == "running" || st == "queued") {
                let active = mine
                    .iter()
                    .find(|(st, _, _, _)| st == "running")
                    .unwrap_or(&mine[0]);
                ("running", active.1.as_str(), None, None)
            } else if mine.iter().all(|(st, _, _, _)| st == "completed") {
                ("completed", "done", None, None)
            } else if mine.iter().all(|(st, _, _, _)| st == "discovered") {
                ("discovered", "discover", None, None)
            } else if mine.iter().all(|(st, _, _, _)| st == "skipped") {
                ("skipped", "discover", mine[0].2.as_deref(), mine[0].3.as_deref())
            } else if mine
                .iter()
                .any(|(st, _, _, _)| st == "completed" || st == "partial")
            {
                let issue = mine
                    .iter()
                    .find(|(_, _, _, msg)| msg.is_some())
                    .unwrap_or(&mine[0]);
                ("partial", issue.1.as_str(), issue.2.as_deref(), issue.3.as_deref())
            } else {
                let first = &mine[0];
                ("failed", first.1.as_str(), first.2.as_deref(), first.3.as_deref())
            };

        let _ = self
            .db
            .update_mother_state(mother_id, status, step, err_code, err_msg)
            .await;
    }

    /// 实时操作：使用母号单条 Sticky 代理从 Team 空间移除指定成员，并立刻刷新持久化快照。
    pub async fn remove_member_from_run(
        &self,
        run_id: &str,
        member_id: &str,
        member_email: &str,
    ) -> AppResult<WorkspaceRunView> {
        let run = self.db.get_run_view(run_id).await?;
        if matches!(run.status.as_str(), "running" | "queued") {
            return Err(AppError::conflict(
                "run_running",
                "该空间正在执行或排队执行流水线任务，请等待当前任务结束后再移除成员",
            ));
        }
        let _action_guard = self.acquire_mother_action_guard(run_id, &run.mother_id)?;
        let ws_id = run
            .platform_workspace_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                AppError::bad_request("workspace_not_discovered", "该母号尚未发现空间，无法移除成员")
            })?;
        let ws_name = run.workspace_name.clone().unwrap_or_else(|| ws_id.clone());
        let target_email = member_email.trim().to_ascii_lowercase();
        if target_email.is_empty() && member_id.trim().is_empty() {
            return Err(AppError::bad_request(
                "invalid_member_target",
                "缺少待移除成员的邮箱或成员 ID",
            ));
        }
        if !target_email.is_empty() && target_email.eq_ignore_ascii_case(&run.mother_email) {
            return Err(AppError::bad_request(
                "cannot_remove_mother",
                "不能移除母号自身",
            ));
        }

        let settings = self.db.get_settings().await?;
        let material = self.db.get_mother_material(&run.mother_id).await?;
        let started = Instant::now();

        let (mut lease, mut http, mut access, used_cached_ws) = self
            .acquire_workspace_access_for_admin_action(run_id, &material, &ws_id, &settings, false)
            .await?;
        let mut proxy_tag = lease.display_tag.clone();

        let mut remove_res = remove_workspace_member(&http, &access, member_id, &target_email).await;
        if matches!(remove_res, Err(ProtocolError::SessionExpired)) && used_cached_ws {
            // 缓存空间 Token / 会话刚过期：自动清理并重换（必要时自动重登母号）后无感重试一次
            drop(lease);
            let _ = self.db.clear_run_workspace_access(run_id).await;
            let (fresh_lease, fresh_http, fresh_access, _) = self
                .acquire_workspace_access_for_admin_action(run_id, &material, &ws_id, &settings, true)
                .await?;
            lease = fresh_lease;
            http = fresh_http;
            access = fresh_access;
            proxy_tag = lease.display_tag.clone();
            remove_res = remove_workspace_member(&http, &access, member_id, &target_email).await;
        }
        match remove_res {
            Ok(http_status) => {
                let _ = self
                    .db
                    .mark_run_child_removed_by_email(run_id, &target_email)
                    .await;
                self.refresh_run_snapshot_after_admin(
                    &run,
                    &material,
                    &http,
                    &access,
                    &ws_id,
                    &ws_name,
                )
                .await;
                self.emit_log(
                    Some(run_id),
                    Some(&run.mother_id),
                    Some(run.mother_email.clone()),
                    None,
                    None,
                    "mother",
                    "remove_member",
                    "info",
                    Some(&proxy_tag),
                    Some(i64::from(http_status)),
                    Some(started.elapsed().as_millis() as i64),
                    None,
                    format!(
                        "已从空间「{}」移除成员 {} 并同步最新席位快照",
                        ws_name,
                        if target_email.is_empty() { member_id } else { &target_email }
                    ),
                )
                .await;
                self.broadcast_run(run_id);
                drop(lease);
                self.db.get_run_view(run_id).await
            }
            Err(err) => {
                let msg = err.to_string();
                self.emit_log(
                    Some(run_id),
                    Some(&run.mother_id),
                    Some(run.mother_email.clone()),
                    None,
                    None,
                    "mother",
                    "remove_member",
                    "error",
                    Some(&proxy_tag),
                    err.http_status(),
                    Some(started.elapsed().as_millis() as i64),
                    Some(err.code()),
                    format!("从空间「{}」移除成员 {} 失败: {}", ws_name, target_email, msg),
                )
                .await;
                drop(lease);
                Err(AppError::bad_request(err.code(), msg))
            }
        }
    }

    /// 实时操作：使用母号通道修改空间内任意已有成员的角色（所有者 Owner / 管理员 Admin / 普通成员 Member），并立刻回读刷新快照。
    pub async fn update_member_role_in_run(
        &self,
        run_id: &str,
        member_id: &str,
        member_email: &str,
        target_role: &str,
    ) -> AppResult<WorkspaceRunView> {
        let run = self.db.get_run_view(run_id).await?;
        if matches!(run.status.as_str(), "running" | "queued") {
            return Err(AppError::conflict(
                "run_running",
                "该空间正在执行或排队执行流水线任务，请等待当前任务结束后再修改成员角色",
            ));
        }
        let _action_guard = self.acquire_mother_action_guard(run_id, &run.mother_id)?;
        let ws_id = run
            .platform_workspace_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                AppError::bad_request("workspace_not_discovered", "该母号尚未发现空间，无法修改成员角色")
            })?;
        let ws_name = run.workspace_name.clone().unwrap_or_else(|| ws_id.clone());
        let target_email = member_email.trim().to_ascii_lowercase();
        if target_email.is_empty() && member_id.trim().is_empty() {
            return Err(AppError::bad_request(
                "invalid_member_target",
                "缺少目标成员邮箱或成员 ID",
            ));
        }
        if !target_email.is_empty() && target_email.eq_ignore_ascii_case(&run.mother_email) {
            return Err(AppError::bad_request(
                "cannot_change_mother_role",
                "不能修改母号自身角色",
            ));
        }

        let (normalized_role, role_label) = match target_role.trim().to_ascii_lowercase().as_str() {
            "owner" | "account-owner" => ("owner", "所有者 (Owner)"),
            "admin" | "account-admin" => ("admin", "管理员 (Admin)"),
            "member" | "standard-user" => ("member", "普通成员 (Member)"),
            _ => {
                return Err(AppError::bad_request(
                    "invalid_target_role",
                    "目标角色仅支持 owner / admin / member",
                ));
            }
        };

        let settings = self.db.get_settings().await?;
        let material = self.db.get_mother_material(&run.mother_id).await?;
        let started = Instant::now();

        let (mut lease, mut http, mut access, used_cached_ws) = self
            .acquire_workspace_access_for_admin_action(run_id, &material, &ws_id, &settings, false)
            .await?;
        let mut proxy_tag = lease.display_tag.clone();

        let mut role_res =
            set_workspace_member_role(&http, &access, member_id, &target_email, normalized_role)
                .await;
        if matches!(role_res, Err(ProtocolError::SessionExpired)) && used_cached_ws {
            drop(lease);
            let _ = self.db.clear_run_workspace_access(run_id).await;
            let (fresh_lease, fresh_http, fresh_access, _) = self
                .acquire_workspace_access_for_admin_action(run_id, &material, &ws_id, &settings, true)
                .await?;
            lease = fresh_lease;
            http = fresh_http;
            access = fresh_access;
            proxy_tag = lease.display_tag.clone();
            role_res =
                set_workspace_member_role(&http, &access, member_id, &target_email, normalized_role)
                    .await;
        }
        match role_res {
            Ok(http_status) => {
                if !target_email.is_empty() {
                    let _ = self
                        .db
                        .sync_run_child_role_by_email(run_id, &target_email, normalized_role)
                        .await;
                }
                self.refresh_run_snapshot_after_admin(
                    &run,
                    &material,
                    &http,
                    &access,
                    &ws_id,
                    &ws_name,
                )
                .await;
                self.emit_log(
                    Some(run_id),
                    Some(&run.mother_id),
                    Some(run.mother_email.clone()),
                    None,
                    None,
                    "mother",
                    "change_role",
                    "info",
                    Some(&proxy_tag),
                    Some(i64::from(http_status)),
                    Some(started.elapsed().as_millis() as i64),
                    None,
                    format!(
                        "已确认空间「{}」成员 {} 的角色为{}（已实时回读确认）",
                        ws_name,
                        if target_email.is_empty() { member_id } else { &target_email },
                        role_label
                    ),
                )
                .await;
                self.broadcast_run(run_id);
                drop(lease);
                self.db.get_run_view(run_id).await
            }
            Err(err) => {
                let msg = err.to_string();
                self.emit_log(
                    Some(run_id),
                    Some(&run.mother_id),
                    Some(run.mother_email.clone()),
                    None,
                    None,
                    "mother",
                    "change_role",
                    "error",
                    Some(&proxy_tag),
                    err.http_status(),
                    Some(started.elapsed().as_millis() as i64),
                    Some(err.code()),
                    format!(
                        "将空间「{}」成员 {} 修改为{}失败: {}",
                        ws_name, target_email, role_label, msg
                    ),
                )
                .await;
                drop(lease);
                Err(AppError::bad_request(err.code(), msg))
            }
        }
    }

    /// 实时操作：使用母号单条 Sticky 代理撤回空间内「暂缓席位 / 待接受邀请」，并立刻刷新持久化快照。
    pub async fn revoke_invite_from_run(
        &self,
        run_id: &str,
        invite_email: &str,
    ) -> AppResult<WorkspaceRunView> {
        let run = self.db.get_run_view(run_id).await?;
        if matches!(run.status.as_str(), "running" | "queued") {
            return Err(AppError::conflict(
                "run_running",
                "该空间正在执行或排队执行流水线任务，请等待当前任务结束后再撤回邀请",
            ));
        }
        let _action_guard = self.acquire_mother_action_guard(run_id, &run.mother_id)?;
        let ws_id = run
            .platform_workspace_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                AppError::bad_request("workspace_not_discovered", "该母号尚未发现空间，无法撤回邀请")
            })?;
        let ws_name = run.workspace_name.clone().unwrap_or_else(|| ws_id.clone());
        let target_email = invite_email.trim().to_ascii_lowercase();
        if target_email.is_empty() {
            return Err(AppError::bad_request(
                "invalid_invite_email",
                "缺少待撤回的邀请邮箱",
            ));
        }

        let settings = self.db.get_settings().await?;
        let material = self.db.get_mother_material(&run.mother_id).await?;
        let started = Instant::now();

        let (mut lease, mut http, mut access, used_cached_ws) = self
            .acquire_workspace_access_for_admin_action(run_id, &material, &ws_id, &settings, false)
            .await?;
        let mut proxy_tag = lease.display_tag.clone();

        let mut revoke_res = revoke_workspace_invite(&http, &access, &target_email).await;
        if matches!(revoke_res, Err(ProtocolError::SessionExpired)) && used_cached_ws {
            drop(lease);
            let _ = self.db.clear_run_workspace_access(run_id).await;
            let (fresh_lease, fresh_http, fresh_access, _) = self
                .acquire_workspace_access_for_admin_action(run_id, &material, &ws_id, &settings, true)
                .await?;
            lease = fresh_lease;
            http = fresh_http;
            access = fresh_access;
            proxy_tag = lease.display_tag.clone();
            revoke_res = revoke_workspace_invite(&http, &access, &target_email).await;
        }
        match revoke_res {
            Ok(http_status) => {
                let _ = self
                    .db
                    .mark_run_child_removed_by_email(run_id, &target_email)
                    .await;
                self.refresh_run_snapshot_after_admin(
                    &run,
                    &material,
                    &http,
                    &access,
                    &ws_id,
                    &ws_name,
                )
                .await;
                self.emit_log(
                    Some(run_id),
                    Some(&run.mother_id),
                    Some(run.mother_email.clone()),
                    None,
                    None,
                    "mother",
                    "revoke_invite",
                    "info",
                    Some(&proxy_tag),
                    Some(i64::from(http_status)),
                    Some(started.elapsed().as_millis() as i64),
                    None,
                    format!("已撤回空间「{}」的暂缓邀请 {} 并释放席位", ws_name, target_email),
                )
                .await;
                self.broadcast_run(run_id);
                drop(lease);
                self.db.get_run_view(run_id).await
            }
            Err(err) => {
                let msg = err.to_string();
                self.emit_log(
                    Some(run_id),
                    Some(&run.mother_id),
                    Some(run.mother_email.clone()),
                    None,
                    None,
                    "mother",
                    "revoke_invite",
                    "error",
                    Some(&proxy_tag),
                    err.http_status(),
                    Some(started.elapsed().as_millis() as i64),
                    Some(err.code()),
                    format!("撤回空间「{}」的暂缓邀请 {} 失败: {}", ws_name, target_email, msg),
                )
                .await;
                drop(lease);
                Err(AppError::bad_request(err.code(), msg))
            }
        }
    }

    /// 统一在管理写操作（移除成员 / 修改角色 / 撤回暂缓邀请）成功后回读最新快照、同步席位与母号聚合状态。
    async fn refresh_run_snapshot_after_admin(
        &self,
        run: &WorkspaceRunView,
        material: &AccountMaterial,
        http: &AccountHttp,
        access: &WorkspaceAccess,
        ws_id: &str,
        ws_name: &str,
    ) {
        if let Ok(latest_snap) = read_workspace_snapshot(http, access).await {
            let _ = self
                .db
                .update_run_workspace_info(
                    &run.id,
                    ws_id,
                    ws_name,
                    &latest_snap.member_role_for_email(&material.email),
                    Some(latest_snap.seat_limit),
                    Some(latest_snap.seat_used),
                    run.target_count,
                )
                .await;
            let _ = self
                .db
                .save_run_snapshot(&run.id, &to_snapshot_cache(&latest_snap))
                .await;
            if run.status == "skipped" && latest_snap.remaining_default_seats > 0 {
                let _ = self
                    .db
                    .update_run_progress(&run.id, "discover", "discovered", None, None, None, true)
                    .await;
            }
        }
        self.sync_mother_aggregate_status(&run.mother_id).await;
    }

    /// 为单次管理写操作（移除成员 / 修改角色 / 撤回暂缓邀请）获取母号单条通道与空间 Token：
    /// - 优先直接复用 SQLite 中尚未过期的空间 Token 与母号会话（0 额外登录/换 Token 请求）；
    /// - 当 `force_refresh = true` 或换 Token 收到 HTTP 401 时，自动刷新空间 Token（必要时自动重登母号并落库）。
    async fn acquire_workspace_access_for_admin_action(
        &self,
        run_id: &str,
        material: &AccountMaterial,
        ws_id: &str,
        settings: &AppSettings,
        force_refresh: bool,
    ) -> AppResult<(StickyLease, AccountHttp, WorkspaceAccess, bool)> {
        let (lease, http, session) = self
            .acquire_mother_authenticated_session(run_id, material, settings, false)
            .await
            .map_err(|(_code, msg)| AppError::bad_request("mother_login_failed", msg))?;

        if !force_refresh {
            if let Ok(Some(cached_ws)) = self.db.get_run_workspace_access(run_id, ws_id).await {
                http.seed_session_cookies(&session);
                return Ok((lease, http, cached_ws, true));
            }
        }

        match exchange_workspace_token(&http, &session, ws_id).await {
            Ok(access) => {
                let _ = self.db.save_run_workspace_access(run_id, &access).await;
                Ok((lease, http, access, false))
            }
            Err(ProtocolError::SessionExpired) => {
                let _ = self.db.clear_mother_session(&material.id).await;
                drop(lease);
                let (fresh_lease, fresh_http, fresh_session) = self
                    .acquire_mother_authenticated_session(run_id, material, settings, false)
                    .await
                    .map_err(|(_code, msg)| AppError::bad_request("mother_login_failed", msg))?;
                let access = exchange_workspace_token(&fresh_http, &fresh_session, ws_id)
                    .await
                    .map_err(|e| AppError::bad_request(e.code(), e.to_string()))?;
                let _ = self.db.save_run_workspace_access(run_id, &access).await;
                Ok((fresh_lease, fresh_http, access, false))
            }
            Err(err) => Err(AppError::bad_request(err.code(), err.to_string())),
        }
    }

    fn broadcast_run(&self, run_id: &str) {
        let _ = self.events.send(SseEvent::RunUpdated {
            run_id: run_id.to_string(),
        });
        let _ = self.events.send(SseEvent::StatsChanged);
    }

    #[allow(clippy::too_many_arguments)]
    async fn emit_log(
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
    ) {
        if let Ok(entry) = self
            .db
            .append_log(
                run_id,
                mother_id,
                mother_email,
                child_id,
                child_email,
                scope,
                stage,
                level,
                proxy_tag,
                http_status,
                duration_ms,
                diagnostic_code,
                message,
            )
            .await
        {
            let _ = self.events.send(SseEvent::LogAppended(entry));
        }
    }

    /// 触发单个或多个子号的纯协议 Sub2API OAuth 授权（支持首次获取、轻量 refresh_token 秒级续期与强制完整重登）：
    /// - `mode`: `"auto"`（默认，已有 refresh_token 先秒级续期，失效则自动回退完整 PKCE）| `"refresh_only"` | `"full"`；
    /// - 立即将状态置为 `authorizing / proxy` 并通过 SSE 推送实时进度；
    /// - 后台按 `child_concurrency` 并发推进，每子号独享一条动态 IPv4 Sticky 代理链路。
    pub async fn trigger_children_sub2_auth(
        &self,
        child_ids: Vec<String>,
        override_run_id: Option<String>,
        override_workspace_id: Option<String>,
        mode: String,
    ) -> AppResult<AuthorizeChildrenSub2Response> {
        let mut unique_ids = Vec::new();
        let mut seen = HashSet::new();
        for id in child_ids {
            let trimmed = id.trim().to_string();
            if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
                unique_ids.push(trimmed);
            }
        }
        if unique_ids.is_empty() {
            return Err(AppError::bad_request(
                "empty_sub2_targets",
                "请至少选择一个子号进行 Sub2API 授权",
            ));
        }

        let norm_mode = match mode.trim().to_ascii_lowercase().as_str() {
            "refresh_only" => "refresh_only".to_string(),
            "full" => "full".to_string(),
            _ => "auto".to_string(),
        };

        let mut started_ids = Vec::new();
        let mut skipped_ids = Vec::new();
        {
            let mut active = self.active_sub2_children.lock().unwrap();
            for id in unique_ids {
                if active.contains(&id) {
                    skipped_ids.push(id);
                } else {
                    active.insert(id.clone());
                    started_ids.push(id);
                }
            }
        }

        if started_ids.is_empty() {
            return Ok(AuthorizeChildrenSub2Response {
                started_ids,
                skipped_ids,
            });
        }

        let settings = self.db.get_settings().await?;
        let concurrency = settings.child_concurrency.clamp(1, 10) as usize;

        for cid in &started_ids {
            let _ = self
                .db
                .update_child_sub2_progress(cid, "authorizing", "proxy", None, None)
                .await;
        }
        if let Some(ref rid) = override_run_id {
            self.broadcast_run(rid);
        }
        let _ = self.events.send(SseEvent::StatsChanged);

        let engine = self.clone();
        let targets = started_ids.clone();
        let cancel_gen = self.sub2_cancel_gen.load(Ordering::Acquire);
        tokio::spawn(async move {
            stream::iter(targets)
                .for_each_concurrent(concurrency, |child_id| {
                    let eng = engine.clone();
                    let s = settings.clone();
                    let rid_override = override_run_id.clone();
                    let ws_override = override_workspace_id.clone();
                    let m = norm_mode.clone();
                    async move {
                        eng.run_single_child_sub2_auth(
                            child_id,
                            rid_override,
                            ws_override,
                            &s,
                            cancel_gen,
                            &m,
                        )
                        .await;
                    }
                })
                .await;
        });

        Ok(AuthorizeChildrenSub2Response {
            started_ids,
            skipped_ids,
        })
    }

    /// 立即停止所有正在排队或重试中的子号 Sub2API OAuth 授权，并将未落库完成的状态平滑回退。
    pub async fn stop_children_sub2_auth(&self) -> AppResult<usize> {
        self.sub2_cancel_gen.fetch_add(1, Ordering::AcqRel);
        let reset = self.db.reset_authorizing_children_sub2().await?;
        let _ = self.events.send(SseEvent::StatsChanged);
        Ok(reset)
    }

    fn is_sub2_cancelled(&self, cancel_gen: u64) -> bool {
        self.sub2_cancel_gen.load(Ordering::Acquire) != cancel_gen
    }

    /// 成 Owner 后紧跟执行的同链路 Sub2 授权（复用入群热 Sticky 代理与登录会话，零额外代理与零重登）。
    #[allow(clippy::too_many_arguments)]
    async fn run_hot_child_sub2_after_owner(
        &self,
        child_id: String,
        child_email: String,
        run_id: String,
        mother_id: String,
        mother_email: String,
        workspace_id: String,
        lease: StickyLease,
        http: AccountHttp,
        personal_session: StoredPersonalSession,
    ) {
        {
            let mut active = self.active_sub2_children.lock().unwrap();
            if !active.insert(child_id.clone()) {
                return;
            }
        }
        let _guard = Sub2ChildGuard {
            engine: self.clone(),
            child_id: child_id.clone(),
            run_id: Some(run_id.clone()),
        };

        let started = Instant::now();
        let proxy_tag = lease.display_tag.clone();
        self.set_sub2_stage(
            &child_id,
            Some(&run_id),
            "authorizing",
            "authorize",
            None,
            None,
        )
        .await;
        self.emit_log(
            Some(&run_id),
            Some(&mother_id),
            Some(mother_email.clone()),
            Some(&child_id),
            Some(child_email.clone()),
            "child",
            "sub2_auth",
            "info",
            Some(&proxy_tag),
            None,
            None,
            None,
            format!(
                "子号 {child_email} 已成 Owner，直接复用同条 Sticky 代理与热会话顺带执行 Sub2API 授权"
            ),
        )
        .await;

        match self
            .execute_codex_oauth_with_logs(
                &http,
                &personal_session,
                &child_id,
                &child_email,
                Some(&run_id),
                Some(&mother_id),
                Some(mother_email.clone()),
                Some(&workspace_id),
                &proxy_tag,
                started,
            )
            .await
        {
            Ok(result) => {
                if let Err(save_err) = self
                    .db
                    .save_child_sub2_json(
                        &child_id,
                        &result.sub2_json,
                        result.workspace_id.as_deref(),
                        result.expires_at.as_deref(),
                    )
                    .await
                {
                    let msg = format!("保存 Sub2 JSON 失败: {save_err}");
                    self.set_sub2_stage(
                        &child_id,
                        Some(&run_id),
                        "failed",
                        "failed",
                        Some(&msg),
                        Some("oauth_failed"),
                    )
                    .await;
                    return;
                }
                let ws_label = result.workspace_id.as_deref().unwrap_or("默认空间");
                let plan_label = result.plan_type.as_deref().unwrap_or("team");
                self.emit_log(
                    Some(&run_id),
                    Some(&mother_id),
                    Some(mother_email),
                    Some(&child_id),
                    Some(child_email),
                    "child",
                    "sub2_auth",
                    "info",
                    Some(&proxy_tag),
                    Some(200),
                    Some(started.elapsed().as_millis() as i64),
                    None,
                    format!(
                        "一条龙直出成功：子号 {} Sub2API JSON 已加密入库（空间 {ws_label} · 套餐 {plan_label}，0 额外代理）",
                        result.email
                    ),
                )
                .await;
                self.broadcast_run(&run_id);
            }
            Err(err) => {
                let msg = err.to_string();
                let err_code = classify_sub2_error_code(&err);
                self.emit_log(
                    Some(&run_id),
                    Some(&mother_id),
                    Some(mother_email),
                    Some(&child_id),
                    Some(child_email.clone()),
                    "child",
                    "sub2_auth",
                    "error",
                    Some(&proxy_tag),
                    err.http_status(),
                    Some(started.elapsed().as_millis() as i64),
                    Some(err_code),
                    format!("子号 {child_email} 成 Owner 后顺带 Sub2 授权失败（可稍后单点重试）: {msg}"),
                )
                .await;
                self.set_sub2_stage(
                    &child_id,
                    Some(&run_id),
                    "failed",
                    "failed",
                    Some(&msg),
                    Some(err_code),
                )
                .await;
            }
        }
        drop(lease);
    }

    async fn run_single_child_sub2_auth(
        &self,
        child_id: String,
        override_run_id: Option<String>,
        override_workspace_id: Option<String>,
        settings: &AppSettings,
        cancel_gen: u64,
        mode: &str,
    ) {
        let (ctx_run_id, ctx_mother_id, ctx_mother_email, ctx_ws_id) = self
            .db
            .get_child_workspace_context(&child_id)
            .await
            .unwrap_or((None, None, None, None));
        let run_id = override_run_id.or(ctx_run_id);
        let preferred_ws_id = override_workspace_id.or(ctx_ws_id);

        let _guard = Sub2ChildGuard {
            engine: self.clone(),
            child_id: child_id.clone(),
            run_id: run_id.clone(),
        };

        if self.is_sub2_cancelled(cancel_gen) {
            let _ = self.db.reset_single_child_sub2_if_authorizing(&child_id).await;
            return;
        }

        let material = match self.db.get_child_material(&child_id).await {
            Ok(m) => m,
            Err(err) => {
                let err_msg = err.to_string();
                let _ = self
                    .db
                    .update_child_sub2_progress(
                        &child_id,
                        "failed",
                        "failed",
                        Some(&err_msg),
                        Some("oauth_failed"),
                    )
                    .await;
                return;
            }
        };

        let existing_sub2_json = if mode != "full" {
            self.db.get_child_sub2_json(&child_id).await.ok().map(|(_, j)| j)
        } else {
            None
        };

        let max_attempts = (settings.proxy_max_retries.max(0) as usize) + 1;
        let mut last_err = "Sub2API OAuth 授权失败".to_string();
        let mut last_err_code = "oauth_failed".to_string();

        for attempt in 1..=max_attempts {
            if self.is_sub2_cancelled(cancel_gen) {
                let _ = self.db.reset_single_child_sub2_if_authorizing(&child_id).await;
                return;
            }
            let started = Instant::now();
            self.set_sub2_stage(
                &child_id,
                run_id.as_deref(),
                "authorizing",
                "proxy",
                None,
                None,
            )
            .await;

            let lease = match self
                .proxy
                .acquire_for_account("child", &material.email, run_id.as_deref())
                .await
            {
                Ok(l) => l,
                Err(err) => {
                    self.emit_log(
                        run_id.as_deref(),
                        ctx_mother_id.as_deref(),
                        ctx_mother_email.clone(),
                        Some(&child_id),
                        Some(material.email.clone()),
                        "proxy",
                        "sub2_auth",
                        "error",
                        None,
                        None,
                        Some(started.elapsed().as_millis() as i64),
                        Some("proxy_network"),
                        format!(
                            "子号 {} 获取 Sub2 授权独立代理失败 ({attempt}/{max_attempts}): {err}",
                            material.email
                        ),
                    )
                    .await;
                    last_err = err.clone();
                    last_err_code = "proxy_network".to_string();
                    if err.contains("认证") || err.contains("HTTP 407") {
                        break;
                    }
                    continue;
                }
            };

            let proxy_tag = lease.display_tag.clone();
            let is_fixed_route = lease.mode == "direct";
            let http = match AccountHttp::new(&lease) {
                Ok(h) => h,
                Err(err) => {
                    last_err = err.to_string();
                    last_err_code = "proxy_network".to_string();
                    continue;
                }
            };

            if self.is_sub2_cancelled(cancel_gen) {
                let _ = self.db.reset_single_child_sub2_if_authorizing(&child_id).await;
                return;
            }

            // 0. 轻量秒级续期通道：当模式为 auto / refresh_only 且已有 Sub2 JSON 时，直接用 refresh_token 1~2 秒续期
            if let Some(ref existing_json) = existing_sub2_json {
                let eng = self.clone();
                let cid = child_id.clone();
                let cemail = material.email.clone();
                let rid = run_id.clone();
                let mid = ctx_mother_id.clone();
                let memail = ctx_mother_email.clone();
                let ptag = proxy_tag.clone();
                let refresh_res = refresh_codex_sub2(
                    &http,
                    &material.email,
                    existing_json,
                    preferred_ws_id.as_deref(),
                    |update| {
                        let eng = eng.clone();
                        let cid = cid.clone();
                        let cemail = cemail.clone();
                        let rid = rid.clone();
                        let mid = mid.clone();
                        let memail = memail.clone();
                        let ptag = ptag.clone();
                        async move {
                            eng.set_sub2_stage(
                                &cid,
                                rid.as_deref(),
                                "authorizing",
                                update.step,
                                None,
                                None,
                            )
                            .await;
                            eng.emit_log(
                                rid.as_deref(),
                                mid.as_deref(),
                                memail,
                                Some(&cid),
                                Some(cemail),
                                "child",
                                "sub2_auth",
                                "info",
                                Some(&ptag),
                                update.http_status,
                                Some(started.elapsed().as_millis() as i64),
                                None,
                                update.message,
                            )
                            .await;
                        }
                    },
                )
                .await;

                match refresh_res {
                    Ok(result) => {
                        if let Err(save_err) = self
                            .db
                            .save_child_sub2_json(
                                &child_id,
                                &result.sub2_json,
                                result.workspace_id.as_deref(),
                                result.expires_at.as_deref(),
                            )
                            .await
                        {
                            last_err = format!("保存续期后 Sub2 JSON 失败: {save_err}");
                            last_err_code = "oauth_failed".to_string();
                            break;
                        }
                        let ws_label = result.workspace_id.as_deref().unwrap_or("默认空间");
                        let plan_label = result.plan_type.as_deref().unwrap_or("oauth");
                        self.emit_log(
                            run_id.as_deref(),
                            ctx_mother_id.as_deref(),
                            ctx_mother_email.clone(),
                            Some(&child_id),
                            Some(material.email.clone()),
                            "child",
                            "sub2_auth",
                            "info",
                            Some(&proxy_tag),
                            Some(200),
                            Some(started.elapsed().as_millis() as i64),
                            None,
                            format!(
                                "子号 {} 通过 refresh_token 秒级续期成功并入库（空间 {ws_label} · 套餐 {plan_label}，免重登）",
                                result.email
                            ),
                        )
                        .await;
                        if let Some(ref rid) = run_id {
                            self.broadcast_run(rid);
                        }
                        let _ = self.events.send(SseEvent::StatsChanged);
                        return;
                    }
                    Err(ref err) if mode == "refresh_only" => {
                        let msg = err.to_string();
                        let code = classify_sub2_error_code(err);
                        let will_retry = err.should_rotate_proxy() && attempt < max_attempts;
                        last_err = format!("仅续期模式失败: {msg}");
                        last_err_code = code.to_string();
                        if will_retry {
                            sleep_retry_backoff(attempt, is_fixed_route).await;
                            continue;
                        }
                        break;
                    }
                    Err(err) => {
                        if matches!(err, ProtocolError::PermissionDenied { .. }) {
                            let msg = err.to_string();
                            last_err = msg.clone();
                            last_err_code = classify_sub2_error_code(&err).to_string();
                            self.emit_log(
                                run_id.as_deref(),
                                ctx_mother_id.as_deref(),
                                ctx_mother_email.clone(),
                                Some(&child_id),
                                Some(material.email.clone()),
                                "child",
                                "sub2_auth",
                                "error",
                                Some(&proxy_tag),
                                err.http_status(),
                                Some(started.elapsed().as_millis() as i64),
                                Some(&last_err_code),
                                format!("子号 {} refresh_token 校验发现账号受限: {msg}", material.email),
                            )
                            .await;
                            break;
                        }
                        self.emit_log(
                            run_id.as_deref(),
                            ctx_mother_id.as_deref(),
                            ctx_mother_email.clone(),
                            Some(&child_id),
                            Some(material.email.clone()),
                            "child",
                            "sub2_auth",
                            "warn",
                            Some(&proxy_tag),
                            err.http_status(),
                            Some(started.elapsed().as_millis() as i64),
                            None,
                            format!(
                                "子号 {} 轻量续期未通过（{}），自动回退完整会话 + PKCE 授权",
                                material.email, err
                            ),
                        )
                        .await;
                    }
                }
            } else if mode == "refresh_only" {
                last_err = "该子号尚未获取过 Sub2 JSON，无法执行仅续期模式，请先执行完整授权".into();
                last_err_code = "oauth_failed".into();
                break;
            }

            self.set_sub2_stage(
                &child_id,
                run_id.as_deref(),
                "authorizing",
                "login",
                None,
                None,
            )
            .await;

            // 1. 优先复用数据库已保存的子号会话，未缓存时自动登录（含取件 URL 优先邮箱验证码）
            let cached_session = self.db.get_child_session(&child_id).await.ok().flatten();
            let mut used_cached = cached_session.is_some();
            let mut personal_session = match cached_session {
                Some(s) => {
                    self.emit_log(
                        run_id.as_deref(),
                        ctx_mother_id.as_deref(),
                        ctx_mother_email.clone(),
                        Some(&child_id),
                        Some(material.email.clone()),
                        "child",
                        "sub2_auth",
                        "info",
                        Some(&proxy_tag),
                        None,
                        Some(started.elapsed().as_millis() as i64),
                        None,
                        format!("子号 {} 复用数据库缓存会话，开始 Codex OAuth 授权", material.email),
                    )
                    .await;
                    s
                }
                None => match login_personal(&http, &material, LoginPreference::EmailOtpFirst).await {
                    Ok(outcome) => {
                        let _ = self.db.save_child_session(&child_id, &outcome.session).await;
                        self.emit_log(
                            run_id.as_deref(),
                            ctx_mother_id.as_deref(),
                            ctx_mother_email.clone(),
                            Some(&child_id),
                            Some(material.email.clone()),
                            "child",
                            "sub2_auth",
                            "info",
                            Some(&proxy_tag),
                            Some(200),
                            Some(started.elapsed().as_millis() as i64),
                            None,
                            format!(
                                "子号 {} 纯协议登录成功（{}），已写入会话缓存并进入 Codex OAuth 授权",
                                material.email, outcome.method_label
                            ),
                        )
                        .await;
                        outcome.session
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let diag_code = classify_sub2_error_code(&err);
                        let will_retry = err.should_rotate_proxy() && attempt < max_attempts;
                        self.emit_log(
                            run_id.as_deref(),
                            ctx_mother_id.as_deref(),
                            ctx_mother_email.clone(),
                            Some(&child_id),
                            Some(material.email.clone()),
                            if err.should_rotate_proxy() { "proxy" } else { "child" },
                            "sub2_auth",
                            if will_retry { "warn" } else { "error" },
                            Some(&proxy_tag),
                            err.http_status(),
                            Some(started.elapsed().as_millis() as i64),
                            Some(diag_code),
                            if will_retry {
                                format!(
                                    "子号 {} 登录遇 {msg}，更换 Sticky 出口重试 ({}/{max_attempts})",
                                    material.email,
                                    attempt + 1
                                )
                            } else {
                                format!("子号 {} 登录失败，无法获取 Sub2 JSON: {msg}", material.email)
                            },
                        )
                        .await;
                        last_err = msg;
                        last_err_code = diag_code.to_string();
                        if will_retry {
                            sleep_retry_backoff(attempt, is_fixed_route).await;
                            continue;
                        }
                        break;
                    }
                },
            };

            if self.is_sub2_cancelled(cancel_gen) {
                let _ = self.db.reset_single_child_sub2_if_authorizing(&child_id).await;
                return;
            }

            // 2. 执行纯协议 Codex OAuth 授权；若命中缓存会话过期，自动在同一代理上无感重登一次再授权
            let mut auth_res = self
                .execute_codex_oauth_with_logs(
                    &http,
                    &personal_session,
                    &child_id,
                    &material.email,
                    run_id.as_deref(),
                    ctx_mother_id.as_deref(),
                    ctx_mother_email.clone(),
                    preferred_ws_id.as_deref(),
                    &proxy_tag,
                    started,
                )
                .await;

            if matches!(auth_res, Err(ProtocolError::SessionExpired)) && used_cached {
                used_cached = false;
                let _ = self.db.clear_child_session(&child_id).await;
                self.set_sub2_stage(
                    &child_id,
                    run_id.as_deref(),
                    "authorizing",
                    "login",
                    None,
                    None,
                )
                .await;
                self.emit_log(
                    run_id.as_deref(),
                    ctx_mother_id.as_deref(),
                    ctx_mother_email.clone(),
                    Some(&child_id),
                    Some(material.email.clone()),
                    "child",
                    "sub2_auth",
                    "warn",
                    Some(&proxy_tag),
                    Some(401),
                    Some(started.elapsed().as_millis() as i64),
                    Some("session_expired"),
                    format!("子号 {} 缓存会话已失效，正在自动重新登录并继续 Sub2 授权", material.email),
                )
                .await;

                match login_personal(&http, &material, LoginPreference::EmailOtpFirst).await {
                    Ok(outcome) => {
                        let _ = self.db.save_child_session(&child_id, &outcome.session).await;
                        personal_session = outcome.session;
                        auth_res = self
                            .execute_codex_oauth_with_logs(
                                &http,
                                &personal_session,
                                &child_id,
                                &material.email,
                                run_id.as_deref(),
                                ctx_mother_id.as_deref(),
                                ctx_mother_email.clone(),
                                preferred_ws_id.as_deref(),
                                &proxy_tag,
                                started,
                            )
                            .await;
                    }
                    Err(relogin_err) => {
                        auth_res = Err(relogin_err);
                    }
                }
            }

            match auth_res {
                Ok(result) => {
                    if let Err(save_err) = self
                        .db
                        .save_child_sub2_json(
                            &child_id,
                            &result.sub2_json,
                            result.workspace_id.as_deref(),
                            result.expires_at.as_deref(),
                        )
                        .await
                    {
                        last_err = format!("保存 Sub2 JSON 至数据库失败: {save_err}");
                        last_err_code = "oauth_failed".to_string();
                        break;
                    }

                    let ws_label = result.workspace_id.as_deref().unwrap_or("默认空间");
                    let plan_label = result.plan_type.as_deref().unwrap_or("oauth");
                    self.emit_log(
                        run_id.as_deref(),
                        ctx_mother_id.as_deref(),
                        ctx_mother_email.clone(),
                        Some(&child_id),
                        Some(material.email.clone()),
                        "child",
                        "sub2_auth",
                        "info",
                        Some(&proxy_tag),
                        Some(200),
                        Some(started.elapsed().as_millis() as i64),
                        None,
                        format!(
                            "子号 {} Sub2API OAuth 授权成功并已加密存入数据库（空间 {ws_label} · 套餐 {plan_label}）",
                            result.email
                        ),
                    )
                    .await;
                    if let Some(ref rid) = run_id {
                        self.broadcast_run(rid);
                    }
                    let _ = self.events.send(SseEvent::StatsChanged);
                    return;
                }
                Err(err) => {
                    if self.is_sub2_cancelled(cancel_gen) {
                        let _ = self.db.reset_single_child_sub2_if_authorizing(&child_id).await;
                        return;
                    }
                    let msg = err.to_string();
                    let diag_code = classify_sub2_error_code(&err);
                    let will_retry = err.should_rotate_proxy() && attempt < max_attempts;
                    self.emit_log(
                        run_id.as_deref(),
                        ctx_mother_id.as_deref(),
                        ctx_mother_email.clone(),
                        Some(&child_id),
                        Some(material.email.clone()),
                        if err.should_rotate_proxy() { "proxy" } else { "child" },
                        "sub2_auth",
                        if will_retry { "warn" } else { "error" },
                        Some(&proxy_tag),
                        err.http_status(),
                        Some(started.elapsed().as_millis() as i64),
                        Some(diag_code),
                        if will_retry {
                            format!(
                                "子号 {} Sub2 授权遇 {msg}，更换 Sticky 出口重试 ({}/{max_attempts})",
                                material.email,
                                attempt + 1
                            )
                        } else {
                            format!("子号 {} Sub2 授权失败: {msg}", material.email)
                        },
                    )
                    .await;
                    last_err = msg;
                    last_err_code = diag_code.to_string();
                    if will_retry {
                        sleep_retry_backoff(attempt, is_fixed_route).await;
                        continue;
                    }
                    break;
                }
            }
        }

        if self.is_sub2_cancelled(cancel_gen) {
            let _ = self.db.reset_single_child_sub2_if_authorizing(&child_id).await;
            return;
        }

        self.set_sub2_stage(
            &child_id,
            run_id.as_deref(),
            "failed",
            "failed",
            Some(&last_err),
            Some(&last_err_code),
        )
        .await;
    }

    /// 触发母号本人纯协议 Sub2API OAuth 授权（复用母号专属绑定代理或全局母号通道 + 缓存会话）。
    pub async fn trigger_mother_sub2_auth(
        &self,
        mother_id: String,
        workspace_id: Option<String>,
        mode: String,
    ) -> AppResult<()> {
        {
            let mut active = self.active_sub2_mothers.lock().unwrap();
            if !active.insert(mother_id.clone()) {
                return Err(AppError::conflict(
                    "mother_sub2_running",
                    "该母号正在执行 Sub2API 授权，请稍候",
                ));
            }
        }

        let _ = self
            .db
            .update_mother_sub2_progress(&mother_id, "authorizing", "proxy", None, None)
            .await;
        let _ = self.events.send(SseEvent::StatsChanged);

        let engine = self.clone();
        let norm_mode = match mode.trim().to_ascii_lowercase().as_str() {
            "refresh_only" => "refresh_only".to_string(),
            "full" => "full".to_string(),
            _ => "auto".to_string(),
        };
        tokio::spawn(async move {
            engine
                .run_mother_sub2_auth(mother_id, workspace_id, norm_mode)
                .await;
        });
        Ok(())
    }

    async fn run_mother_sub2_auth(
        &self,
        mother_id: String,
        workspace_id: Option<String>,
        mode: String,
    ) {
        let _guard = Sub2MotherGuard {
            engine: self.clone(),
            mother_id: mother_id.clone(),
        };

        let material = match self.db.get_mother_material(&mother_id).await {
            Ok(m) => m,
            Err(err) => {
                let msg = err.to_string();
                let _ = self
                    .db
                    .update_mother_sub2_progress(
                        &mother_id,
                        "failed",
                        "failed",
                        Some(&msg),
                        Some("oauth_failed"),
                    )
                    .await;
                return;
            }
        };

        let settings = self.db.get_settings().await.unwrap_or_default();
        let bound_proxy = self
            .db
            .get_mother_bound_proxy(&mother_id)
            .await
            .ok()
            .flatten();
        let preferred_ws_id = match workspace_id.filter(|s| !s.trim().is_empty()) {
            Some(ws) => Some(ws),
            None => self
                .db
                .get_mother_primary_workspace_id(&mother_id)
                .await
                .ok()
                .flatten(),
        };
        let existing_sub2_json = if mode != "full" {
            self.db.get_mother_sub2_json(&mother_id).await.ok().map(|(_, j)| j)
        } else {
            None
        };

        let max_attempts = (settings.proxy_max_retries.max(0) as usize) + 1;
        let mut last_err = "母号 Sub2API OAuth 授权失败".to_string();
        let mut last_err_code = "oauth_failed".to_string();

        for attempt in 1..=max_attempts {
            let started = Instant::now();
            let _ = self
                .db
                .update_mother_sub2_progress(&mother_id, "authorizing", "proxy", None, None)
                .await;
            let _ = self.events.send(SseEvent::StatsChanged);

            let lease = match self
                .proxy
                .acquire_for_account_with_options(
                    "mother",
                    &material.email,
                    None,
                    attempt - 1,
                    bound_proxy.as_deref(),
                )
                .await
            {
                Ok(l) => l,
                Err(err) => {
                    last_err = err;
                    last_err_code = "proxy_network".to_string();
                    continue;
                }
            };
            let proxy_tag = lease.display_tag.clone();
            let is_fixed_route = matches!(lease.mode.as_str(), "direct" | "local_proxy" | "bound_proxy");
            let http = match AccountHttp::new(&lease) {
                Ok(h) => h,
                Err(err) => {
                    last_err = err.to_string();
                    last_err_code = "proxy_network".to_string();
                    continue;
                }
            };

            // 1. 优先尝试 refresh_token 轻量续期
            if let Some(ref existing_json) = existing_sub2_json {
                let eng = self.clone();
                let mid = mother_id.clone();
                let memail = material.email.clone();
                let ptag = proxy_tag.clone();
                let refresh_res = refresh_codex_sub2(
                    &http,
                    &material.email,
                    existing_json,
                    preferred_ws_id.as_deref(),
                    |update| {
                        let eng = eng.clone();
                        let mid = mid.clone();
                        let memail = memail.clone();
                        let ptag = ptag.clone();
                        async move {
                            let _ = eng
                                .db
                                .update_mother_sub2_progress(
                                    &mid,
                                    "authorizing",
                                    update.step,
                                    None,
                                    None,
                                )
                                .await;
                            let _ = eng.events.send(SseEvent::StatsChanged);
                            eng.emit_log(
                                None,
                                Some(&mid),
                                Some(memail),
                                None,
                                None,
                                "mother",
                                "sub2_auth",
                                "info",
                                Some(&ptag),
                                update.http_status,
                                Some(started.elapsed().as_millis() as i64),
                                None,
                                update.message,
                            )
                            .await;
                        }
                    },
                )
                .await;

                if let Ok(result) = refresh_res {
                    if self
                        .db
                        .save_mother_sub2_json(
                            &mother_id,
                            &result.sub2_json,
                            result.workspace_id.as_deref(),
                            result.expires_at.as_deref(),
                        )
                        .await
                        .is_ok()
                    {
                        self.emit_log(
                            None,
                            Some(&mother_id),
                            Some(material.email.clone()),
                            None,
                            None,
                            "mother",
                            "sub2_auth",
                            "info",
                            Some(&proxy_tag),
                            Some(200),
                            Some(started.elapsed().as_millis() as i64),
                            None,
                            format!(
                                "母号 {} 通过 refresh_token 轻量续期成功并入库",
                                result.email
                            ),
                        )
                        .await;
                        let _ = self.events.send(SseEvent::StatsChanged);
                        return;
                    }
                } else if mode == "refresh_only" {
                    last_err = "母号 refresh_token 续期失败，请执行完整授权".into();
                    last_err_code = "oauth_failed".into();
                    break;
                }
            }

            let _ = self
                .db
                .update_mother_sub2_progress(&mother_id, "authorizing", "login", None, None)
                .await;
            let _ = self.events.send(SseEvent::StatsChanged);

            let cached = self.db.get_mother_session(&mother_id).await.ok().flatten();
            let used_cached = cached.is_some();
            let mut session = match cached {
                Some(s) => s,
                None => match login_personal(
                    &http,
                    &material,
                    LoginPreference::PasswordFirstWithEmailFallback,
                )
                .await
                {
                    Ok(outcome) => {
                        let _ = self.db.save_mother_session(&mother_id, &outcome.session).await;
                        outcome.session
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let code = classify_sub2_error_code(&err);
                        let will_retry = err.should_rotate_proxy() && attempt < max_attempts;
                        last_err = msg;
                        last_err_code = code.to_string();
                        if will_retry {
                            sleep_retry_backoff(attempt, is_fixed_route).await;
                            continue;
                        }
                        break;
                    }
                },
            };

            let eng = self.clone();
            let mid = mother_id.clone();
            let memail = material.email.clone();
            let ptag = proxy_tag.clone();
            let mut auth_res = authorize_codex_sub2(
                &http,
                &session,
                &material.email,
                preferred_ws_id.as_deref(),
                |update| {
                    let eng = eng.clone();
                    let mid = mid.clone();
                    let memail = memail.clone();
                    let ptag = ptag.clone();
                    async move {
                        let _ = eng
                            .db
                            .update_mother_sub2_progress(
                                &mid,
                                "authorizing",
                                update.step,
                                None,
                                None,
                            )
                            .await;
                        let _ = eng.events.send(SseEvent::StatsChanged);
                        eng.emit_log(
                            None,
                            Some(&mid),
                            Some(memail),
                            None,
                            None,
                            "mother",
                            "sub2_auth",
                            "info",
                            Some(&ptag),
                            update.http_status,
                            Some(started.elapsed().as_millis() as i64),
                            None,
                            update.message,
                        )
                        .await;
                    }
                },
            )
            .await;

            if matches!(auth_res, Err(ProtocolError::SessionExpired)) && used_cached {
                let _ = self.db.clear_mother_session(&mother_id).await;
                if let Ok(outcome) = login_personal(
                    &http,
                    &material,
                    LoginPreference::PasswordFirstWithEmailFallback,
                )
                .await
                {
                    let _ = self.db.save_mother_session(&mother_id, &outcome.session).await;
                    session = outcome.session;
                    let eng2 = self.clone();
                    let mid2 = mother_id.clone();
                    let memail2 = material.email.clone();
                    let ptag2 = proxy_tag.clone();
                    auth_res = authorize_codex_sub2(
                        &http,
                        &session,
                        &material.email,
                        preferred_ws_id.as_deref(),
                        |update| {
                            let eng = eng2.clone();
                            let mid = mid2.clone();
                            let memail = memail2.clone();
                            let ptag = ptag2.clone();
                            async move {
                                let _ = eng
                                    .db
                                    .update_mother_sub2_progress(
                                        &mid,
                                        "authorizing",
                                        update.step,
                                        None,
                                        None,
                                    )
                                    .await;
                                let _ = eng.events.send(SseEvent::StatsChanged);
                                eng.emit_log(
                                    None,
                                    Some(&mid),
                                    Some(memail),
                                    None,
                                    None,
                                    "mother",
                                    "sub2_auth",
                                    "info",
                                    Some(&ptag),
                                    update.http_status,
                                    Some(started.elapsed().as_millis() as i64),
                                    None,
                                    update.message,
                                )
                                .await;
                            }
                        },
                    )
                    .await;
                }
            }

            match auth_res {
                Ok(result) => {
                    if let Err(save_err) = self
                        .db
                        .save_mother_sub2_json(
                            &mother_id,
                            &result.sub2_json,
                            result.workspace_id.as_deref(),
                            result.expires_at.as_deref(),
                        )
                        .await
                    {
                        last_err = format!("保存母号 Sub2 JSON 失败: {save_err}");
                        last_err_code = "oauth_failed".to_string();
                        break;
                    }
                    self.emit_log(
                        None,
                        Some(&mother_id),
                        Some(material.email.clone()),
                        None,
                        None,
                        "mother",
                        "sub2_auth",
                        "info",
                        Some(&proxy_tag),
                        Some(200),
                        Some(started.elapsed().as_millis() as i64),
                        None,
                        format!(
                            "母号 {} Sub2API OAuth 授权成功并已加密存入数据库（空间 {} · 套餐 {}）",
                            result.email,
                            result.workspace_id.as_deref().unwrap_or("默认"),
                            result.plan_type.as_deref().unwrap_or("team")
                        ),
                    )
                    .await;
                    let _ = self.events.send(SseEvent::StatsChanged);
                    return;
                }
                Err(err) => {
                    let msg = err.to_string();
                    let code = classify_sub2_error_code(&err);
                    let will_retry = err.should_rotate_proxy() && attempt < max_attempts;
                    self.emit_log(
                        None,
                        Some(&mother_id),
                        Some(material.email.clone()),
                        None,
                        None,
                        "mother",
                        "sub2_auth",
                        if will_retry { "warn" } else { "error" },
                        Some(&proxy_tag),
                        err.http_status(),
                        Some(started.elapsed().as_millis() as i64),
                        Some(code),
                        format!("母号 {} Sub2 授权异常: {msg}", material.email),
                    )
                    .await;
                    last_err = msg;
                    last_err_code = code.to_string();
                    if will_retry {
                        sleep_retry_backoff(attempt, is_fixed_route).await;
                        continue;
                    }
                    break;
                }
            }
        }

        let _ = self
            .db
            .update_mother_sub2_progress(
                &mother_id,
                "failed",
                "failed",
                Some(&last_err),
                Some(&last_err_code),
            )
            .await;
        let _ = self.events.send(SseEvent::StatsChanged);
    }

    /// 触发单个或多个子号的存活性 / 封号 / 掉车体检（并发执行，支持随时停止）。
    pub async fn trigger_children_health_check(
        &self,
        child_ids: Vec<String>,
    ) -> AppResult<CheckChildrenHealthResponse> {
        let mut unique_ids = Vec::new();
        let mut seen = HashSet::new();
        for id in child_ids {
            let trimmed = id.trim().to_string();
            if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
                unique_ids.push(trimmed);
            }
        }
        if unique_ids.is_empty() {
            return Err(AppError::bad_request(
                "empty_health_targets",
                "请至少选择一个子号进行存活性体检",
            ));
        }

        let mut started_ids = Vec::new();
        let mut skipped_ids = Vec::new();
        {
            let mut active = self.active_health_children.lock().unwrap();
            for id in unique_ids {
                if active.contains(&id) {
                    skipped_ids.push(id);
                } else {
                    active.insert(id.clone());
                    started_ids.push(id);
                }
            }
        }
        if started_ids.is_empty() {
            return Ok(CheckChildrenHealthResponse {
                started_ids,
                skipped_ids,
            });
        }

        let settings = self.db.get_settings().await?;
        let concurrency = settings.child_concurrency.clamp(1, 10) as usize;
        let cancel_gen = self.health_cancel_gen.load(Ordering::Acquire);
        let engine = self.clone();
        let targets = started_ids.clone();

        tokio::spawn(async move {
            stream::iter(targets)
                .for_each_concurrent(concurrency, |child_id| {
                    let eng = engine.clone();
                    let s = settings.clone();
                    async move {
                        eng.run_single_child_health_check(child_id, &s, cancel_gen)
                            .await;
                    }
                })
                .await;
        });

        Ok(CheckChildrenHealthResponse {
            started_ids,
            skipped_ids,
        })
    }

    pub async fn stop_children_health_check(&self) -> usize {
        self.health_cancel_gen.fetch_add(1, Ordering::AcqRel);
        let active = self.active_health_children.lock().unwrap().len();
        let _ = self.events.send(SseEvent::StatsChanged);
        active
    }

    async fn run_single_child_health_check(
        &self,
        child_id: String,
        settings: &AppSettings,
        cancel_gen: u64,
    ) {
        let _guard = HealthChildGuard {
            engine: self.clone(),
            child_id: child_id.clone(),
        };
        if self.health_cancel_gen.load(Ordering::Acquire) != cancel_gen {
            return;
        }

        let Ok(material) = self.db.get_child_material(&child_id).await else {
            return;
        };
        let (ctx_run_id, ctx_mother_id, ctx_mother_email, ctx_ws_id) = self
            .db
            .get_child_workspace_context(&child_id)
            .await
            .unwrap_or((None, None, None, None));

        let max_attempts = (settings.proxy_max_retries.clamp(0, 3) as usize) + 1;
        let mut last_err = "存活性体检失败".to_string();

        for attempt in 1..=max_attempts {
            if self.health_cancel_gen.load(Ordering::Acquire) != cancel_gen {
                return;
            }
            let started = Instant::now();
            let lease = match self
                .proxy
                .acquire_for_account("child", &material.email, ctx_run_id.as_deref())
                .await
            {
                Ok(l) => l,
                Err(err) => {
                    last_err = err;
                    continue;
                }
            };
            let proxy_tag = lease.display_tag.clone();
            let is_fixed_route = lease.mode == "direct";
            let http = match AccountHttp::new(&lease) {
                Ok(h) => h,
                Err(err) => {
                    last_err = err.to_string();
                    continue;
                }
            };

            let cached = self.db.get_child_session(&child_id).await.ok().flatten();
            let used_cached = cached.is_some();
            let session = match cached {
                Some(s) => s,
                None => match login_personal(&http, &material, LoginPreference::EmailOtpFirst).await {
                    Ok(outcome) => {
                        let _ = self.db.save_child_session(&child_id, &outcome.session).await;
                        outcome.session
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let diag = classify_sub2_error_code(&err);
                        if err.should_rotate_proxy() && attempt < max_attempts {
                            sleep_retry_backoff(attempt, is_fixed_route).await;
                            continue;
                        }
                        let health = match diag {
                            "account_banned" => "banned",
                            "phone_required" => "phone_required",
                            "invalid_credentials" => "invalid_cred",
                            _ => "error",
                        };
                        let _ = self
                            .db
                            .update_child_health(&child_id, health, None, Some(&msg))
                            .await;
                        self.emit_log(
                            ctx_run_id.as_deref(),
                            ctx_mother_id.as_deref(),
                            ctx_mother_email.clone(),
                            Some(&child_id),
                            Some(material.email.clone()),
                            "child",
                            "health_check",
                            "warn",
                            Some(&proxy_tag),
                            err.http_status(),
                            Some(started.elapsed().as_millis() as i64),
                            Some(diag),
                            format!("子号 {} 体检结果 [{health}]: {msg}", material.email),
                        )
                        .await;
                        return;
                    }
                },
            };

            let mut report_res =
                inspect_account_health(&http, &session, ctx_ws_id.as_deref()).await;
            if matches!(report_res, Err(ProtocolError::SessionExpired)) && used_cached {
                let _ = self.db.clear_child_session(&child_id).await;
                if let Ok(outcome) =
                    login_personal(&http, &material, LoginPreference::EmailOtpFirst).await
                {
                    let _ = self.db.save_child_session(&child_id, &outcome.session).await;
                    report_res =
                        inspect_account_health(&http, &outcome.session, ctx_ws_id.as_deref()).await;
                }
            }

            match report_res {
                Ok(report) => {
                    let err_opt = if report.status == "healthy_team" {
                        None
                    } else {
                        Some(report.detail.as_str())
                    };
                    let _ = self
                        .db
                        .update_child_health(
                            &child_id,
                            report.status,
                            report.plan_type.as_deref(),
                            err_opt,
                        )
                        .await;
                    self.emit_log(
                        ctx_run_id.as_deref(),
                        ctx_mother_id.as_deref(),
                        ctx_mother_email.clone(),
                        Some(&child_id),
                        Some(material.email.clone()),
                        "child",
                        "health_check",
                        if report.status == "healthy_team" { "info" } else { "warn" },
                        Some(&proxy_tag),
                        Some(200),
                        Some(started.elapsed().as_millis() as i64),
                        None,
                        format!("子号 {} 体检完成 [{}]: {}", material.email, report.status, report.detail),
                    )
                    .await;
                    return;
                }
                Err(err) => {
                    let msg = err.to_string();
                    if err.should_rotate_proxy() && attempt < max_attempts {
                        sleep_retry_backoff(attempt, is_fixed_route).await;
                        continue;
                    }
                    last_err = msg;
                    break;
                }
            }
        }

        let _ = self
            .db
            .update_child_health(&child_id, "error", None, Some(&last_err))
            .await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_codex_oauth_with_logs(
        &self,
        http: &AccountHttp,
        session: &StoredPersonalSession,
        child_id: &str,
        child_email: &str,
        run_id: Option<&str>,
        mother_id: Option<&str>,
        mother_email: Option<String>,
        preferred_workspace_id: Option<&str>,
        proxy_tag: &str,
        started: Instant,
    ) -> Result<crate::protocol::oauth::Sub2OAuthResult, ProtocolError> {
        let eng = self.clone();
        let cid = child_id.to_string();
        let cemail = child_email.to_string();
        let rid = run_id.map(str::to_string);
        let mid = mother_id.map(str::to_string);
        let ptag = proxy_tag.to_string();

        authorize_codex_sub2(http, session, child_email, preferred_workspace_id, |update| {
            let eng = eng.clone();
            let cid = cid.clone();
            let cemail = cemail.clone();
            let rid = rid.clone();
            let mid = mid.clone();
            let memail = mother_email.clone();
            let ptag = ptag.clone();
            async move {
                eng.set_sub2_stage(&cid, rid.as_deref(), "authorizing", update.step, None, None)
                    .await;
                eng.emit_log(
                    rid.as_deref(),
                    mid.as_deref(),
                    memail,
                    Some(&cid),
                    Some(cemail),
                    "child",
                    "sub2_auth",
                    "info",
                    Some(&ptag),
                    update.http_status,
                    Some(started.elapsed().as_millis() as i64),
                    None,
                    update.message,
                )
                .await;
            }
        })
        .await
    }

    async fn set_sub2_stage(
        &self,
        child_id: &str,
        run_id: Option<&str>,
        status: &str,
        step: &str,
        error: Option<&str>,
        error_code: Option<&str>,
    ) {
        let _ = self
            .db
            .update_child_sub2_progress(child_id, status, step, error, error_code)
            .await;
        if let Some(rid) = run_id {
            self.broadcast_run(rid);
        }
        let _ = self.events.send(SseEvent::StatsChanged);
    }
}

fn sleep_human_jitter(min_ms: u64, max_ms: u64) -> impl std::future::Future<Output = ()> {
    let ms = if max_ms <= min_ms {
        min_ms
    } else {
        rand::thread_rng().gen_range(min_ms..=max_ms)
    };
    tokio::time::sleep(Duration::from_millis(ms))
}

/// 遇风控/限流/网络瞬断重试前的指数退避 + 随机抖动（固定直连通道间隔稍长，避免原地连打 429）。
fn sleep_retry_backoff(attempt: usize, is_fixed_route: bool) -> impl std::future::Future<Output = ()> {
    let shift = (attempt.saturating_sub(1)).min(3) as u32;
    let base = if is_fixed_route { 2200u64 } else { 1100u64 };
    let min_ms = (base << shift).min(8000);
    let max_ms = (min_ms + 1200).min(10000);
    sleep_human_jitter(min_ms, max_ms)
}

fn to_snapshot_cache(snap: &crate::protocol::workspace::WorkspaceSnapshot) -> WorkspaceSnapshotCache {
    WorkspaceSnapshotCache {
        synced_at: now_iso(),
        subscription_active: snap.subscription_active,
        active_until: snap.active_until.clone(),
        seat_limit: snap.seat_limit,
        seat_used: snap.seat_used,
        held_seats_default: snap.held_seats_default,
        pending_invites_default: snap.pending_invites_default,
        remaining_default_seats: snap.remaining_default_seats,
        members: snap
            .members
            .iter()
            .map(|m| WorkspaceMemberSummary {
                member_id: m.member_id.clone(),
                email: m.email.clone(),
                role: m.role.clone(),
                seat_type: m.seat_type.clone(),
                status: m.status.clone(),
            })
            .collect(),
        invites: snap
            .invites
            .iter()
            .map(|i| WorkspaceMemberSummary {
                member_id: i.member_id.clone(),
                email: i.email.clone(),
                role: i.role.clone(),
                seat_type: i.seat_type.clone(),
                status: i.status.clone(),
            })
            .collect(),
    }
}
