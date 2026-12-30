use std::convert::Infallible;
use std::path::PathBuf;
use std::time::Duration;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, patch, post},
};
use futures::stream::Stream;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio_stream::{StreamExt as _, wrappers::BroadcastStream};

use crate::crypto::verify_remote_password;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::pipeline::PipelineEngine;
use crate::proxy::ProxyManager;

#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub proxy: ProxyManager,
    pub pipeline: PipelineEngine,
    pub events: broadcast::Sender<SseEvent>,
    pub data_dir: PathBuf,
}

pub fn api_router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/dashboard", get(get_dashboard))
        .route("/telemetry/activity", get(get_activity_telemetry))
        .route("/events", get(sse_events))
        .route("/logs", get(list_logs))
        .route("/logs/export.txt", get(export_logs_txt))
        // 批量 Studio 任务与任务中心
        .route("/batches", get(list_batches).post(create_batch))
        .route("/batches/{batch_id}", get(get_batch))
        .route("/batches/{batch_id}/stop", post(stop_batch))
        .route("/batches/{batch_id}/retry-failed", post(retry_batch_failed))
        // 流水线控制
        .route("/pipeline/start", post(start_pipeline))
        .route("/pipeline/pause", post(pause_pipeline))
        .route("/pipeline/resume", post(resume_pipeline))
        .route("/runs/{run_id}/retry", post(retry_run))
        .route("/runs/{run_id}/members/remove", post(remove_run_member))
        .route("/runs/{run_id}/members/role", post(update_run_member_role))
        .route("/runs/{run_id}/invites/revoke", post(revoke_run_invite))
        .route("/runs/{run_id}/export-children.txt", get(export_run_children_txt))
        .route("/runs/{run_id}/children/{child_id}/retry", post(retry_child))
        .route(
            "/runs/{run_id}/children/{child_id}/replace",
            post(replace_child),
        )
        // 母号池、定向邀请与母号本人 Sub2 授权
        .route("/mothers", get(list_mothers).delete(delete_mothers))
        .route("/mothers/import", post(import_mothers))
        .route("/mothers/export", post(export_mothers))
        .route("/mothers/{id}", patch(update_mother))
        .route("/mothers/{id}/invite-children", post(invite_mother_children))
        .route("/mothers/{id}/sub2/authorize", post(authorize_mother_sub2))
        .route("/mothers/{id}/sub2.json", get(download_mother_sub2_json))
        .route("/mothers/{id}/sub2/push", post(push_mother_sub2))
        // 子号池、存活性体检与 Sub2API 授权导出/直推
        .route("/children", get(list_children).delete(delete_children))
        .route("/children/import", post(import_children))
        .route("/children/export", post(export_children))
        .route("/children/sub2/authorize", post(authorize_children_sub2))
        .route("/children/sub2/stop", post(stop_children_sub2))
        .route("/children/sub2/export", post(export_children_sub2_bundle))
        .route("/children/sub2/push", post(push_children_sub2))
        .route("/children/health/check", post(check_children_health))
        .route("/children/health/stop", post(stop_children_health))
        .route("/children/health/status", get(get_children_health_status))
        .route("/children/{id}", patch(update_child))
        .route("/children/{id}/sub2.json", get(download_child_sub2_json))
        .route("/children/{id}/sub2/preview", get(preview_child_sub2_json))
        .route("/children/{id}/evict-workspace", post(evict_child_from_workspace))
        .route("/children/{id}/material", get(get_child_material_line))
        .route("/children/{id}/material.txt", get(download_child_material_txt))
        // 系统信息、日志清理、Sub2API 测通与 SQLite 加密备份/还原
        .route("/settings/sub2api/test", post(test_sub2api_connection_api))
        .route("/system/info", get(get_system_info))
        .route("/system/logs/cleanup", post(cleanup_system_logs))
        .route("/system/backups/create", post(create_system_hot_backup))
        .route("/system/backups/export-bundle", post(export_system_backup_bundle))
        .route(
            "/system/backups/restore-bundle",
            post(restore_system_backup_bundle).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        // 结果导出
        .route("/exports/owner-children.txt", get(export_owner_children_txt))
        .route("/exports/all-children.txt", get(export_all_children_txt))
        .route(
            "/exports/workspace-summary.csv",
            get(export_workspace_summary_csv),
        )
        .route("/exports/failed-accounts.txt", get(export_failed_accounts_txt))
        // 代理与系统设置
        .route("/settings", get(get_settings).put(update_settings))
        .route("/proxy/config", get(get_proxy_config).put(save_proxy_config))
        .route("/proxy/test", post(test_proxy))
        .route("/proxy/active", get(list_active_proxies))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            optional_remote_auth_middleware,
        ));

    Router::new()
        .route("/health", get(health))
        .route("/auth/status", get(auth_status))
        .merge(protected)
        .with_state(state)
}

/// 可选的远程访问密码校验：默认本机 `127.0.0.1` 免登录直达；仅当用户在设置中主动开启远程访问密码时才校验 `X-TSW-Password` 头或 `?token=` 查询参数。
async fn optional_remote_auth_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let Some(hash) = state.db.get_remote_password_hash().await? else {
        return Ok(next.run(req).await);
    };

    let provided = req
        .headers()
        .get("x-tsw-password")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| {
            req.uri().query().and_then(|q| {
                url::form_urlencoded::parse(q.as_bytes())
                    .find(|(k, _)| k == "token")
                    .map(|(_, v)| v.into_owned())
            })
        });

    match provided {
        Some(pw) if verify_remote_password(&pw, &hash) => Ok(next.run(req).await),
        _ => Err(AppError::unauthorized(
            "remote_auth_required",
            "已启用远程访问密码保护，请输入访问密码",
        )),
    }
}

#[derive(Serialize)]
struct HealthResp {
    service: &'static str,
    status: &'static str,
    version: &'static str,
}

async fn health() -> Json<HealthResp> {
    Json(HealthResp {
        service: "teamseatwatch",
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthStatusResp {
    remote_auth_enabled: bool,
}

async fn auth_status(State(state): State<AppState>) -> AppResult<Json<AuthStatusResp>> {
    let settings = state.db.get_settings().await?;
    Ok(Json(AuthStatusResp {
        remote_auth_enabled: settings.remote_auth_enabled,
    }))
}

#[derive(Deserialize)]
struct RunListQuery {
    status: Option<String>,
    search: Option<String>,
}

async fn get_dashboard(
    State(state): State<AppState>,
    Query(q): Query<RunListQuery>,
) -> AppResult<Json<DashboardResponse>> {
    let settings = state.db.get_settings().await?;
    let proxy_view = state.db.get_proxy_config_view().await?;
    let stats = state
        .db
        .dashboard_stats(
            state.pipeline.is_paused(),
            proxy_view.mode,
            state.proxy.active_count(),
        )
        .await?;
    let runs = state
        .db
        .list_runs(q.status.as_deref(), q.search.as_deref())
        .await?;

    Ok(Json(DashboardResponse {
        stats,
        settings,
        runs,
    }))
}

async fn sse_events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.events.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|msg| match msg {
        Ok(event) => serde_json::to_string(&event)
            .ok()
            .map(|data| Ok(Event::default().data(data))),
        Err(_) => None,
    });
    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LogQuery {
    run_id: Option<String>,
    mother_id: Option<String>,
    child_id: Option<String>,
    level: Option<String>,
    stage: Option<String>,
    limit: Option<i64>,
}

async fn list_logs(
    State(state): State<AppState>,
    Query(q): Query<LogQuery>,
) -> AppResult<Json<Vec<ExecutionLogView>>> {
    let items = state
        .db
        .list_logs(
            q.run_id.as_deref().filter(|s| !s.is_empty()),
            q.mother_id.as_deref().filter(|s| !s.is_empty()),
            q.child_id.as_deref().filter(|s| !s.is_empty()),
            q.level.as_deref().filter(|s| !s.is_empty()),
            q.stage.as_deref().filter(|s| !s.is_empty()),
            q.limit.unwrap_or(200),
        )
        .await?;
    Ok(Json(items))
}

async fn export_logs_txt(
    State(state): State<AppState>,
    Query(q): Query<LogQuery>,
) -> AppResult<Response> {
    let items = state
        .db
        .list_logs(
            q.run_id.as_deref().filter(|s| !s.is_empty()),
            q.mother_id.as_deref().filter(|s| !s.is_empty()),
            q.child_id.as_deref().filter(|s| !s.is_empty()),
            q.level.as_deref().filter(|s| !s.is_empty()),
            q.stage.as_deref().filter(|s| !s.is_empty()),
            q.limit.unwrap_or(1000),
        )
        .await?;
    let mut out = String::new();
    for l in items.into_iter().rev() {
        let proxy = l
            .proxy_tag
            .as_deref()
            .map(|p| format!(" [{p}]"))
            .unwrap_or_default();
        let status = l
            .http_status
            .map(|s| format!(" [HTTP {s}]"))
            .unwrap_or_default();
        let dur = l
            .duration_ms
            .map(|d| format!(" [{d}ms]"))
            .unwrap_or_default();
        let acct = l
            .child_email
            .as_deref()
            .or(l.mother_email.as_deref())
            .map(|e| format!(" ({e})"))
            .unwrap_or_default();
        out.push_str(&format!(
            "[{}] [{}] [{}]{}{}{}{} {}\n",
            l.created_at,
            l.level.to_ascii_uppercase(),
            l.stage,
            proxy,
            status,
            dur,
            acct,
            l.message
        ));
    }
    Ok(download_response(
        "doraemon-execution-logs.txt",
        "text/plain; charset=utf-8",
        out,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TelemetryQuery {
    range: Option<String>,
    mother_id: Option<String>,
}

async fn get_activity_telemetry(
    State(state): State<AppState>,
    Query(q): Query<TelemetryQuery>,
) -> AppResult<Json<ActivityTelemetryView>> {
    let view = state
        .db
        .activity_telemetry(
            q.range.as_deref().unwrap_or("24h"),
            q.mother_id.as_deref().filter(|s| !s.is_empty()),
        )
        .await?;
    Ok(Json(view))
}

#[derive(Deserialize)]
struct BatchListQuery {
    limit: Option<i64>,
}

async fn list_batches(
    State(state): State<AppState>,
    Query(q): Query<BatchListQuery>,
) -> AppResult<Json<Vec<BatchTaskSummaryView>>> {
    let items = state.db.list_batches(q.limit.unwrap_or(80)).await?;
    Ok(Json(items))
}

async fn create_batch(
    State(state): State<AppState>,
    Json(req): Json<CreateBatchRequest>,
) -> AppResult<Json<BatchTaskDetailView>> {
    let settings = state.db.get_settings().await?;
    let detail = state.db.create_batch_task(req, &settings).await?;
    state.pipeline.resume();
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(detail))
}

async fn get_batch(
    State(state): State<AppState>,
    Path(batch_id): Path<String>,
) -> AppResult<Json<BatchTaskDetailView>> {
    let detail = state.db.get_batch_detail(&batch_id).await?;
    Ok(Json(detail))
}

async fn stop_batch(
    State(state): State<AppState>,
    Path(batch_id): Path<String>,
) -> AppResult<Json<BatchTaskDetailView>> {
    let detail = state.db.stop_batch_task(&batch_id).await?;
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(detail))
}

async fn retry_batch_failed(
    State(state): State<AppState>,
    Path(batch_id): Path<String>,
) -> AppResult<Json<BatchTaskDetailView>> {
    let detail = state.db.retry_batch_failed(&batch_id).await?;
    state.pipeline.resume();
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(detail))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartPipelineResp {
    queued_count: usize,
    run_ids: Vec<String>,
}

async fn start_pipeline(
    State(state): State<AppState>,
    Json(req): Json<StartPipelineRequest>,
) -> AppResult<Json<StartPipelineResp>> {
    let mode = if req.mode == "discover_only" {
        "discover_only"
    } else {
        "full"
    };
    let settings = state.db.get_settings().await?;
    let target_mothers = if req.scope == "selected" {
        if req.mother_ids.is_empty() {
            return Err(AppError::bad_request("no_mothers_selected", "请先勾选要运行的母号"));
        }
        req.mother_ids
    } else {
        state.db.list_pending_mother_ids().await?
    };

    let run_ids = state
        .db
        .enqueue_mother_runs(&target_mothers, mode, settings.default_seats_per_workspace)
        .await?;

    state.pipeline.resume();
    let _ = state.events.send(SseEvent::StatsChanged);

    Ok(Json(StartPipelineResp {
        queued_count: run_ids.len(),
        run_ids,
    }))
}

#[derive(Serialize)]
struct PauseResp {
    paused: bool,
}

async fn pause_pipeline(State(state): State<AppState>) -> Json<PauseResp> {
    state.pipeline.pause();
    Json(PauseResp { paused: true })
}

async fn resume_pipeline(State(state): State<AppState>) -> Json<PauseResp> {
    state.pipeline.resume();
    Json(PauseResp { paused: false })
}

async fn retry_run(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
) -> AppResult<Json<WorkspaceRunView>> {
    let run = state.pipeline.retry_run(&run_id).await?;
    Ok(Json(run))
}

async fn remove_run_member(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
    Json(req): Json<RemoveWorkspaceMemberRequest>,
) -> AppResult<Json<WorkspaceRunView>> {
    let run = state
        .pipeline
        .remove_member_from_run(&run_id, &req.member_id, &req.email)
        .await?;
    Ok(Json(run))
}

async fn update_run_member_role(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
    Json(req): Json<UpdateWorkspaceMemberRoleRequest>,
) -> AppResult<Json<WorkspaceRunView>> {
    let run = state
        .pipeline
        .update_member_role_in_run(&run_id, &req.member_id, &req.email, &req.role)
        .await?;
    Ok(Json(run))
}

async fn revoke_run_invite(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
    Json(req): Json<RevokeWorkspaceInviteRequest>,
) -> AppResult<Json<WorkspaceRunView>> {
    let run = state
        .pipeline
        .revoke_invite_from_run(&run_id, &req.email)
        .await?;
    Ok(Json(run))
}

async fn export_run_children_txt(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
) -> AppResult<Response> {
    let text = state.db.export_run_children_txt(&run_id).await?;
    Ok(download_response(
        "workspace-children.txt",
        "text/plain; charset=utf-8",
        text,
    ))
}

async fn invite_mother_children(
    State(state): State<AppState>,
    Path(mother_id): Path<String>,
    Json(req): Json<DirectInviteChildrenRequest>,
) -> AppResult<Json<DirectInviteChildrenResponse>> {
    let settings = state.db.get_settings().await?;
    let resp = state
        .db
        .create_direct_invite_batch(&mother_id, req, &settings)
        .await?;
    state.pipeline.resume();
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(resp))
}

async fn retry_child(
    State(state): State<AppState>,
    Path((run_id, child_id)): Path<(String, String)>,
) -> AppResult<Json<WorkspaceRunView>> {
    let run = state.pipeline.retry_single_child(&run_id, &child_id).await?;
    Ok(Json(run))
}

async fn replace_child(
    State(state): State<AppState>,
    Path((run_id, child_id)): Path<(String, String)>,
) -> AppResult<Json<WorkspaceRunView>> {
    let run = state.db.get_run_view(&run_id).await?;
    if run.status == "running" {
        return Err(AppError::conflict(
            "run_running",
            "该空间任务正在运行中，请等待本轮结束后再替换子号",
        ));
    }
    let replaced = state.db.replace_failed_child(&run_id, &child_id).await?;
    let _ = state
        .db
        .append_log(
            Some(&run_id),
            Some(&run.mother_id),
            Some(run.mother_email.clone()),
            Some(&replaced.child_id),
            Some(replaced.email.clone()),
            "child",
            "replace",
            "info",
            None,
            None,
            None,
            None,
            format!("已从空闲池补位新子号 {}，重新入队执行", replaced.email),
        )
        .await;
    let updated = state.pipeline.retry_run(&run_id).await?;
    Ok(Json(updated))
}

#[derive(Deserialize)]
struct AccountListQuery {
    search: Option<String>,
    status: Option<String>,
}

async fn list_mothers(
    State(state): State<AppState>,
    Query(q): Query<AccountListQuery>,
) -> AppResult<Json<Vec<MotherAccountView>>> {
    let items = state
        .db
        .list_mothers(q.search.as_deref(), q.status.as_deref())
        .await?;
    Ok(Json(items))
}

async fn import_mothers(
    State(state): State<AppState>,
    Json(req): Json<ImportAccountsRequest>,
) -> AppResult<Json<ImportAccountsResult>> {
    if req.content.trim().is_empty() {
        return Err(AppError::bad_request("empty_import", "请粘贴或上传账号文本"));
    }
    let res = state
        .db
        .import_mothers_with_options(&req.content, req.update_existing)
        .await?;
    if req.auto_start && !res.imported_ids.is_empty() {
        let settings = state.db.get_settings().await?;
        let _ = state
            .db
            .enqueue_mother_runs(
                &res.imported_ids,
                "full",
                settings.default_seats_per_workspace,
            )
            .await?;
        state.pipeline.resume();
    }
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(res))
}

async fn update_mother(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateAccountMaterialRequest>,
) -> AppResult<Json<serde_json::Value>> {
    state.db.update_mother_material(&id, req).await?;
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn delete_mothers(
    State(state): State<AppState>,
    Json(req): Json<BatchIdsRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let deleted = state.db.delete_mothers(&req.ids).await?;
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(serde_json::json!({ "deleted": deleted })))
}

async fn export_mothers(
    State(state): State<AppState>,
    Json(req): Json<ExportAccountsRequest>,
) -> AppResult<Response> {
    let ids = if req.ids.is_empty() {
        None
    } else {
        Some(req.ids.as_slice())
    };
    let text = state.db.export_mothers_filtered(ids, &req.format).await?;
    let filename = if req.format == "emails" {
        "mothers-emails.txt"
    } else {
        "mothers.txt"
    };
    Ok(download_response(filename, "text/plain; charset=utf-8", text))
}

async fn export_children(
    State(state): State<AppState>,
    Json(req): Json<ExportAccountsRequest>,
) -> AppResult<Response> {
    let ids = if req.ids.is_empty() {
        None
    } else {
        Some(req.ids.as_slice())
    };
    let text = state
        .db
        .export_children_filtered(ids, req.pool_status.as_deref(), &req.format, req.sub2_only)
        .await?;
    let filename = if req.format == "emails" {
        if req.sub2_only {
            "children-sub2-emails.txt"
        } else {
            "children-emails.txt"
        }
    } else if req.sub2_only {
        "children-sub2-accounts.txt"
    } else {
        "children.txt"
    };
    Ok(download_response(filename, "text/plain; charset=utf-8", text))
}

async fn list_children(
    State(state): State<AppState>,
    Query(q): Query<AccountListQuery>,
) -> AppResult<Json<Vec<ChildAccountView>>> {
    let items = state
        .db
        .list_children(q.search.as_deref(), q.status.as_deref())
        .await?;
    Ok(Json(items))
}

async fn import_children(
    State(state): State<AppState>,
    Json(req): Json<ImportAccountsRequest>,
) -> AppResult<Json<ImportAccountsResult>> {
    if req.content.trim().is_empty() {
        return Err(AppError::bad_request("empty_import", "请粘贴或上传子号文本"));
    }
    let res = state
        .db
        .import_children_with_options(&req.content, req.update_existing)
        .await?;
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(res))
}

async fn update_child(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateAccountMaterialRequest>,
) -> AppResult<Json<serde_json::Value>> {
    state.db.update_child_material(&id, req).await?;
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn delete_children(
    State(state): State<AppState>,
    Json(req): Json<BatchIdsRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let deleted = state.db.delete_children(&req.ids).await?;
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(serde_json::json!({ "deleted": deleted })))
}

async fn authorize_mother_sub2(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<AuthorizeMotherSub2Request>>,
) -> AppResult<Json<serde_json::Value>> {
    let req = body.map(|b| b.0).unwrap_or_default();
    state
        .pipeline
        .trigger_mother_sub2_auth(id, req.workspace_id, req.mode)
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn download_mother_sub2_json(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let (email, json_body) = state.db.get_mother_sub2_json(&id).await?;
    let safe_email = sanitize_filename_token(&email);
    let filename = format!("{safe_email}-mother-sub2api-import-oauth.json");
    Ok(download_response(
        &filename,
        "application/json; charset=utf-8",
        json_body,
    ))
}

async fn push_mother_sub2(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<PushSub2Response>> {
    let settings = state.db.get_settings().await?;
    let token = state.db.get_sub2_api_token().await?;
    let (_email, json_body) = state.db.get_mother_sub2_json(&id).await?;
    let (endpoint, message) = crate::protocol::oauth::push_bundle_to_sub2api(
        &settings.sub2_api_base_url,
        token.as_deref(),
        &json_body,
    )
    .await
    .map_err(|msg| AppError::bad_request("sub2_push_failed", msg))?;
    let _ = state.db.mark_mother_sub2_pushed(&id).await;
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(PushSub2Response {
        pushed_count: 1,
        endpoint,
        message,
    }))
}

async fn authorize_children_sub2(
    State(state): State<AppState>,
    Json(req): Json<AuthorizeChildrenSub2Request>,
) -> AppResult<Json<AuthorizeChildrenSub2Response>> {
    let resp = state
        .pipeline
        .trigger_children_sub2_auth(req.child_ids, req.run_id, req.workspace_id, req.mode)
        .await?;
    Ok(Json(resp))
}

async fn stop_children_sub2(
    State(state): State<AppState>,
) -> AppResult<Json<serde_json::Value>> {
    let stopped = state.pipeline.stop_children_sub2_auth().await?;
    Ok(Json(serde_json::json!({ "stopped": stopped })))
}

async fn download_child_sub2_json(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let (email, json_body) = state.db.get_child_sub2_json(&id).await?;
    let safe_email = sanitize_filename_token(&email);
    let filename = format!("{safe_email}-sub2api-import-oauth.json");
    Ok(download_response(
        &filename,
        "application/json; charset=utf-8",
        json_body,
    ))
}

async fn preview_child_sub2_json(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<ChildSub2PreviewResponse>> {
    Ok(Json(state.db.get_child_sub2_preview(&id).await?))
}

async fn evict_child_from_workspace(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<WorkspaceRunView>> {
    let (run_id, member_id, email) = state.db.get_child_eviction_target(&id).await?;
    let run = state
        .pipeline
        .remove_member_from_run(&run_id, &member_id, &email)
        .await?;
    let _ = state.db.update_child_pool_status(&id, "invalid").await;
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(run))
}

async fn test_sub2api_connection_api(
    State(state): State<AppState>,
    body: Option<Json<TestSub2ApiRequest>>,
) -> AppResult<Json<TestSub2ApiResponse>> {
    let req = body.map(|b| b.0).unwrap_or_default();
    let settings = state.db.get_settings().await?;
    let base_url = req
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(settings.sub2_api_base_url);
    let token = match req
        .admin_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(t) => Some(t.to_string()),
        None => state.db.get_sub2_api_token().await?,
    };
    match crate::protocol::oauth::test_sub2api_connection(&base_url, token.as_deref()).await {
        Ok((endpoint, latency_ms, message)) => Ok(Json(TestSub2ApiResponse {
            ok: true,
            endpoint,
            latency_ms,
            message,
        })),
        Err(message) => Ok(Json(TestSub2ApiResponse {
            ok: false,
            endpoint: base_url,
            latency_ms: 0,
            message,
        })),
    }
}

async fn export_children_sub2_bundle(
    State(state): State<AppState>,
    Json(req): Json<ExportSub2BundleRequest>,
) -> AppResult<Response> {
    let ids = if req.child_ids.is_empty() {
        None
    } else {
        Some(req.child_ids.as_slice())
    };
    let (count, _ids, json_body) = state
        .db
        .export_children_sub2_bundle(ids, req.run_id.as_deref())
        .await?;
    let filename = format!("sub2api-import-oauth-{count}-accounts.json");
    Ok(download_response(
        &filename,
        "application/json; charset=utf-8",
        json_body,
    ))
}

async fn push_children_sub2(
    State(state): State<AppState>,
    Json(req): Json<PushSub2Request>,
) -> AppResult<Json<PushSub2Response>> {
    let settings = state.db.get_settings().await?;
    let token = state.db.get_sub2_api_token().await?;

    if let Some(mid) = req.mother_id.as_deref().filter(|s| !s.trim().is_empty()) {
        let (_email, json_body) = state.db.get_mother_sub2_json(mid).await?;
        let (endpoint, message) = crate::protocol::oauth::push_bundle_to_sub2api(
            &settings.sub2_api_base_url,
            token.as_deref(),
            &json_body,
        )
        .await
        .map_err(|msg| AppError::bad_request("sub2_push_failed", msg))?;
        let _ = state.db.mark_mother_sub2_pushed(mid).await;
        let _ = state.events.send(SseEvent::StatsChanged);
        return Ok(Json(PushSub2Response {
            pushed_count: 1,
            endpoint,
            message,
        }));
    }

    let ids = if req.child_ids.is_empty() {
        None
    } else {
        Some(req.child_ids.as_slice())
    };
    let (count, pushed_ids, json_body) = state
        .db
        .export_children_sub2_bundle(ids, req.run_id.as_deref())
        .await?;
    let (endpoint, message) = crate::protocol::oauth::push_bundle_to_sub2api(
        &settings.sub2_api_base_url,
        token.as_deref(),
        &json_body,
    )
    .await
    .map_err(|msg| AppError::bad_request("sub2_push_failed", msg))?;
    let _ = state.db.mark_children_sub2_pushed(&pushed_ids).await;
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(PushSub2Response {
        pushed_count: count,
        endpoint,
        message,
    }))
}

async fn check_children_health(
    State(state): State<AppState>,
    Json(req): Json<CheckChildrenHealthRequest>,
) -> AppResult<Json<CheckChildrenHealthResponse>> {
    let resp = state
        .pipeline
        .trigger_children_health_check(req.child_ids)
        .await?;
    Ok(Json(resp))
}

async fn stop_children_health(
    State(state): State<AppState>,
) -> AppResult<Json<serde_json::Value>> {
    let stopped = state.pipeline.stop_children_health_check().await;
    Ok(Json(serde_json::json!({ "stopped": stopped })))
}

async fn get_children_health_status(
    State(state): State<AppState>,
) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "activeCount": state.pipeline.active_health_count() }))
}

async fn get_system_info(State(state): State<AppState>) -> AppResult<Json<SystemInfoView>> {
    let db_path = state.data_dir.join("teamseatwatch.db");
    let db_size_bytes = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
    let log_count = state.db.log_count().await.unwrap_or(0);
    let backups = Database::list_backups(&state.data_dir);
    Ok(Json(SystemInfoView {
        version: env!("CARGO_PKG_VERSION").to_string(),
        data_dir: state.data_dir.to_string_lossy().to_string(),
        db_size_bytes,
        log_count,
        backups,
    }))
}

async fn cleanup_system_logs(
    State(state): State<AppState>,
    body: Option<Json<CleanupLogsRequest>>,
) -> AppResult<Json<serde_json::Value>> {
    let settings = state.db.get_settings().await?;
    let days = body
        .and_then(|b| b.0.retention_days)
        .unwrap_or(settings.log_retention_days);
    let deleted = state.db.cleanup_old_logs(days).await?;
    let remaining = state.db.log_count().await.unwrap_or(0);
    Ok(Json(serde_json::json!({
        "deleted": deleted,
        "remaining": remaining,
        "retentionDays": days
    })))
}

async fn create_system_hot_backup(
    State(state): State<AppState>,
) -> AppResult<Json<BackupFileView>> {
    let created = state.db.create_hot_backup(&state.data_dir).await?;
    Ok(Json(created))
}

async fn export_system_backup_bundle(
    State(state): State<AppState>,
    Json(req): Json<ExportBackupBundleRequest>,
) -> AppResult<Response> {
    let bytes = state
        .db
        .export_encrypted_backup_bundle(&state.data_dir, &req.passphrase)
        .await?;
    let ts = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let filename = format!("doraemon-tsw-backup-{ts}.tswbak");
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(disp) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, disp);
    }
    Ok((headers, bytes).into_response())
}

async fn restore_system_backup_bundle(
    State(state): State<AppState>,
    Json(req): Json<RestoreBackupBundleRequest>,
) -> AppResult<Json<serde_json::Value>> {
    use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
    let raw = BASE64
        .decode(req.bundle_base64.trim())
        .map_err(|_| AppError::bad_request("invalid_bundle_base64", "上传的备份包编码无效"))?;
    let message = state
        .db
        .stage_restore_encrypted_backup_bundle(&state.data_dir, &req.passphrase, &raw)
        .await?;
    Ok(Json(serde_json::json!({ "ok": true, "message": message })))
}

fn sanitize_filename_token(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '+' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

async fn get_child_material_line(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<ChildMaterialLineResponse>> {
    let (email, line) = state.db.export_single_child_material_line(&id).await?;
    Ok(Json(ChildMaterialLineResponse { email, line }))
}

async fn download_child_material_txt(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let (email, line) = state.db.export_single_child_material_line(&id).await?;
    let safe_email: String = email
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '+' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let filename = format!("{safe_email}-account.txt");
    Ok(download_response(
        &filename,
        "text/plain; charset=utf-8",
        format!("{line}\n"),
    ))
}

async fn export_owner_children_txt(State(state): State<AppState>) -> AppResult<Response> {
    let text = state.db.export_children_txt(Some("owner")).await?;
    Ok(download_response(
        "owner-children.txt",
        "text/plain; charset=utf-8",
        text,
    ))
}

async fn export_all_children_txt(State(state): State<AppState>) -> AppResult<Response> {
    let text = state.db.export_children_txt(None).await?;
    Ok(download_response(
        "all-children.txt",
        "text/plain; charset=utf-8",
        text,
    ))
}

async fn export_workspace_summary_csv(State(state): State<AppState>) -> AppResult<Response> {
    let csv = state.db.export_workspace_summary_csv().await?;
    Ok(download_response(
        "workspace-summary.csv",
        "text/csv; charset=utf-8",
        csv,
    ))
}

async fn export_failed_accounts_txt(State(state): State<AppState>) -> AppResult<Response> {
    let txt = state.db.export_failed_accounts_txt().await?;
    Ok(download_response(
        "failed-accounts.txt",
        "text/plain; charset=utf-8",
        txt,
    ))
}

async fn get_settings(State(state): State<AppState>) -> AppResult<Json<AppSettings>> {
    Ok(Json(state.db.get_settings().await?))
}

async fn update_settings(
    State(state): State<AppState>,
    Json(req): Json<UpdateSettingsRequest>,
) -> AppResult<Json<AppSettings>> {
    let updated = state.db.update_settings(req).await?;
    state.pipeline.wake();
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(updated))
}

async fn get_proxy_config(State(state): State<AppState>) -> AppResult<Json<ProxyConfigView>> {
    Ok(Json(state.db.get_proxy_config_view().await?))
}

async fn save_proxy_config(
    State(state): State<AppState>,
    Json(req): Json<SaveProxyConfigRequest>,
) -> AppResult<Json<ProxyConfigView>> {
    let saved = state.proxy.save_config(req).await?;
    let _ = state.events.send(SseEvent::StatsChanged);
    Ok(Json(saved))
}

#[derive(Deserialize)]
struct ProxyTestQuery {
    target: Option<String>,
}

async fn test_proxy(
    State(state): State<AppState>,
    Query(q): Query<ProxyTestQuery>,
) -> AppResult<Json<ProxyTestResult>> {
    Ok(Json(
        state.proxy.test_connectivity(q.target.as_deref()).await?,
    ))
}

async fn list_active_proxies(
    State(state): State<AppState>,
) -> Json<Vec<ActiveProxyLeaseView>> {
    Json(state.proxy.active_leases())
}

fn download_response(filename: &str, content_type: &'static str, body: String) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(disp) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, disp);
    }
    (headers, body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::Vault;

    #[tokio::test]
    async fn api_end_to_end_import_proxy_settings_and_remote_auth() {
        let vault = Vault::from_bytes([11u8; 32]);
        let db = Database::connect_memory(vault.clone()).await;
        let (events, _) = broadcast::channel::<SseEvent>(64);
        let proxy = ProxyManager::new(db.clone(), vault, events.clone());
        let pipeline = PipelineEngine::new(db.clone(), proxy.clone(), events.clone());
        let state = AppState {
            db,
            proxy,
            pipeline,
            events,
            data_dir: std::env::temp_dir().join(format!("tsw-api-test-{}", uuid::Uuid::new_v4())),
        };

        let app = Router::new().nest("/api/v1", api_router(state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base = format!("http://{addr}/api/v1");
        let client = wreq::Client::builder().no_proxy().build().unwrap();

        // 1. 健康检查
        let health: serde_json::Value = client
            .get(format!("{base}/health"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(health["status"], "ok");

        // 2. 导入母号（含无 2FA 与有 2FA）及子号
        let imp_m: serde_json::Value = client
            .post(format!("{base}/mothers/import"))
            .json(&serde_json::json!({
                "content": "m1@test.com----pw1----JBSWY3DPEHPK3PXP\nm2@test.com----pw2",
                "autoStart": false
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(imp_m["imported"], 2);
        assert_eq!(imp_m["withoutTotp"], 1);

        let imp_c: serde_json::Value = client
            .post(format!("{base}/children/import"))
            .json(&serde_json::json!({
                "content": "c1@test.com----p1\nc2@test.com----p2\nc3@test.com----p3\nc4@test.com----p4",
                "autoStart": false
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(imp_c["imported"], 4);

        // 3. 保存按需动态代理配置
        let proxy_saved: serde_json::Value = client
            .put(format!("{base}/proxy/config"))
            .json(&serde_json::json!({
                "mode": "cliproxy",
                "username": "demo_user",
                "password": "demo_password",
                "host": "us.cliproxy.io",
                "port": 443,
                "protocol": "socks5h",
                "country": "US",
                "sessionMinutes": 60
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(proxy_saved["mode"], "cliproxy");
        assert_eq!(proxy_saved["passwordSet"], true);

        // 4. 查询 Dashboard 指标
        let dash: serde_json::Value = client
            .get(format!("{base}/dashboard"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(dash["stats"]["totalMothers"], 2);
        assert_eq!(dash["stats"]["idleChildren"], 4);
        assert_eq!(dash["stats"]["proxyMode"], "cliproxy");

        // 5. 开启可选远程访问密码并验证拦截/放行
        let _ = client
            .put(format!("{base}/settings"))
            .json(&serde_json::json!({
                "defaultSeatsPerWorkspace": 4,
                "motherConcurrency": 5,
                "childConcurrency": 4,
                "proxyMaxRetries": 3,
                "remoteAuthEnabled": true,
                "remotePassword": "secret-pass-123"
            }))
            .send()
            .await
            .unwrap();

        let denied = client
            .get(format!("{base}/dashboard"))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status().as_u16(), 401);

        let allowed = client
            .get(format!("{base}/dashboard"))
            .header("X-TSW-Password", "secret-pass-123")
            .send()
            .await
            .unwrap();
        assert_eq!(allowed.status().as_u16(), 200);

        // 6. 测试批量 Studio 批次创建、停止、重试失败与筛选导出
        let mother_ids: Vec<String> = imp_m["importedIds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let batch: serde_json::Value = client
            .post(format!("{base}/batches"))
            .header("X-TSW-Password", "secret-pass-123")
            .json(&serde_json::json!({
                "kind": "discover",
                "motherIds": mother_ids,
                "seatMode": "fill_all",
                "targetSeats": 4,
                "motherConcurrency": 4
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let batch_id = batch["summary"]["id"].as_str().unwrap().to_string();
        assert_eq!(batch["summary"]["kind"], "discover");
        assert_eq!(batch["summary"]["totalCount"], 2);
        assert_eq!(batch["summary"]["queuedCount"], 2);
        assert_eq!(batch["items"].as_array().unwrap().len(), 2);

        // 停止批次派发 -> 所有 queued 变为 paused，批次变为 stopped
        let stopped: serde_json::Value = client
            .post(format!("{base}/batches/{batch_id}/stop"))
            .header("X-TSW-Password", "secret-pass-123")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(stopped["summary"]["status"], "stopped");
        assert_eq!(stopped["summary"]["queuedCount"], 0);

        // 批量重试失败/暂停项 -> 重新入队且批次恢复 running
        let retried: serde_json::Value = client
            .post(format!("{base}/batches/{batch_id}/retry-failed"))
            .header("X-TSW-Password", "secret-pass-123")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(retried["summary"]["status"], "running");
        assert_eq!(retried["summary"]["queuedCount"], 2);

        // 批次列表返回刚创建的批次
        let batch_list: serde_json::Value = client
            .get(format!("{base}/batches"))
            .header("X-TSW-Password", "secret-pass-123")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(batch_list.as_array().unwrap().len(), 1);

        // 子号纯邮箱导出
        let child_emails_txt = client
            .post(format!("{base}/children/export"))
            .header("X-TSW-Password", "secret-pass-123")
            .json(&serde_json::json!({ "ids": [], "format": "emails" }))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(child_emails_txt.lines().count(), 4);

        // 定向现场导入子号并发起邀请（4 段含 remail 取件 URL）
        let pickup = "https://remail.best/pickup?email=child123456%40example.com&token=st_00000000-0000-0000-0000-000000000000";
        let direct_invite: serde_json::Value = client
            .post(format!("{base}/mothers/{}/invite-children", mother_ids[0]))
            .header("X-TSW-Password", "secret-pass-123")
            .json(&serde_json::json!({
                "content": format!("child123456@example.com----DemoPass123!@----JBSWY3DPEHPK3PXP----{pickup}"),
                "childConcurrency": 2
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(direct_invite["importResult"]["imported"], 1);
        assert_eq!(direct_invite["importResult"]["withPickupUrl"], 1);
        assert_eq!(direct_invite["batch"]["summary"]["seatMode"], "explicit");
        assert_eq!(
            direct_invite["batch"]["items"][0]["run"]["children"][0]["hasPickupUrl"],
            true
        );

        // 停止 Sub2 授权接口可用性检查
        let stop_sub2: serde_json::Value = client
            .post(format!("{base}/children/sub2/stop"))
            .header("X-TSW-Password", "secret-pass-123")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(stop_sub2["stopped"], 0);

        // 系统信息与日志清理接口检查
        let sys_info: serde_json::Value = client
            .get(format!("{base}/system/info"))
            .header("X-TSW-Password", "secret-pass-123")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sys_info["version"], env!("CARGO_PKG_VERSION"));

        let cleaned: serde_json::Value = client
            .post(format!("{base}/system/logs/cleanup"))
            .header("X-TSW-Password", "secret-pass-123")
            .json(&serde_json::json!({ "retentionDays": 30 }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cleaned["retentionDays"], 30);
    }
}
