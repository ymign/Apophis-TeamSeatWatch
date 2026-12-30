mod api;
mod crypto;
mod db;
mod error;
mod models;
mod pipeline;
mod proxy;
mod protocol;
mod static_assets;

use std::net::SocketAddr;
use std::path::PathBuf;

use axum::Router;
use tokio::sync::broadcast;
use tower_http::cors::{Any, CorsLayer};
use tracing_subscriber::{EnvFilter, fmt};

use crate::api::{AppState, api_router};
use crate::crypto::Vault;
use crate::db::Database;
use crate::models::SseEvent;
use crate::pipeline::PipelineEngine;
use crate::proxy::ProxyManager;

#[tokio::main]
async fn main() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("teamseatwatch=info,tower_http=warn"));
    fmt().with_env_filter(filter).init();

    let data_dir = std::env::var("TSW_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("data")))
                .unwrap_or_else(|| PathBuf::from("./data"))
        });

    let bind_addr = std::env::var("TSW_BIND").unwrap_or_else(|_| "127.0.0.1:18443".to_string());
    let addr: SocketAddr = bind_addr
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 18443)));

    let key_path = data_dir.join("master.key");
    let db_path = data_dir.join("teamseatwatch.db");

    // 若上次操作提交了待还原加密备份包，在打开 SQLite 之前原子应用替换
    match Database::apply_pending_restore_if_exists(&data_dir) {
        Ok(true) => tracing::info!("检测到待还原备份包，已自动完成原子还原！"),
        Ok(false) => {}
        Err(err) => tracing::error!(error = %err, "应用待还原备份包失败"),
    }

    let vault = Vault::load_or_create(&key_path).expect("无法加载或创建本地加密主密钥");
    let db = Database::connect(&db_path, vault.clone())
        .await
        .expect("无法初始化本地 SQLite 数据库");

    let (events_tx, _) = broadcast::channel::<SseEvent>(1024);
    let proxy = ProxyManager::new(db.clone(), vault, events_tx.clone());
    let pipeline = PipelineEngine::new(db.clone(), proxy.clone(), events_tx.clone());
    pipeline.clone().spawn_dispatcher();
    pipeline.clone().spawn_maintenance_loop(data_dir.clone());

    let state = AppState {
        db,
        proxy,
        pipeline,
        events: events_tx,
        data_dir: data_dir.clone(),
    };

    let app = Router::new()
        .nest("/api/v1", api_router(state))
        .fallback(static_assets::serve_static)
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        );

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|e| panic!("端口 {addr} 监听失败（可能已被占用）: {e}"));

    tracing::info!("Apophis-TeamSeatWatch 2.0 已就绪: http://{addr}");
    tracing::info!("本地数据目录: {}", data_dir.display());

    // 若未显式禁止自动打开浏览器（兼容 TSW_NO_OPEN 与 TSW_NO_BROWSER），在 Windows 下启动后自动打开工作台
    let suppress_open = std::env::var("TSW_NO_OPEN").is_ok()
        || std::env::var("TSW_NO_BROWSER").is_ok();
    if !suppress_open && addr.ip().is_loopback() {
        let open_url = format!("http://{addr}");
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", &open_url])
            .spawn();
    }

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("HTTP 服务运行异常");
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("收到退出信号，正在优雅关闭服务...");
}
