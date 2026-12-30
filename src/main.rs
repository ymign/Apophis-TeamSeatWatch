mod api;
mod crypto;
mod db;
mod error;
mod models;
mod pipeline;
mod proxy;
mod protocol;
mod static_assets;

use std::io::{self, IsTerminal};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use axum::Router;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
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

    // 兼容 TSW_NO_OPEN 与 TSW_NO_BROWSER，关闭浏览器自动拉起与交互式回车阻塞
    let suppress_open =
        std::env::var("TSW_NO_OPEN").is_ok() || std::env::var("TSW_NO_BROWSER").is_ok();

    // 1. 优先绑定监听端口（早于打开 SQLite，避免重复双击打开第二个实例时触碰运行中的数据库或待还原备份）
    let listener = match TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(bind_err) => {
            let probe_addr = display_or_probe_addr(addr);
            if probe_existing_workbench(probe_addr).await {
                let open_url = format!("http://{probe_addr}");
                tracing::info!(
                    "检测到「哆啦A梦 · TSW 工作台」已在 {open_url} 运行，正在为你直接打开浏览器页面..."
                );
                open_browser_url(&open_url, suppress_open);
                return;
            }
            fatal_startup_error(
                &format!("端口 {addr} 监听失败（可能已被其他程序占用）"),
                &bind_err.to_string(),
                &format!(
                    "1. 关闭占用 {} 端口的其他程序后重新双击启动；\n  2. 或在 start.bat 中设置 TSW_BIND=127.0.0.1:18444 换用新端口。",
                    addr.port()
                ),
                suppress_open,
            );
        }
    };

    let key_path = data_dir.join("master.key");
    let db_path = data_dir.join("teamseatwatch.db");

    // 2. 若上次操作提交了待还原加密备份包，在打开 SQLite 之前原子应用替换
    match Database::apply_pending_restore_if_exists(&data_dir) {
        Ok(true) => tracing::info!("检测到待还原备份包，已自动完成原子还原！"),
        Ok(false) => {}
        Err(err) => tracing::error!(error = %err, "应用待还原备份包失败"),
    }

    let vault = match Vault::load_or_create(&key_path) {
        Ok(v) => v,
        Err(err) => fatal_startup_error(
            "无法加载或创建本地加密主密钥 (master.key)",
            &err.to_string(),
            &format!("请检查目录写入权限：{}", data_dir.display()),
            suppress_open,
        ),
    };
    let db = match Database::connect(&db_path, vault.clone()).await {
        Ok(d) => d,
        Err(err) => fatal_startup_error(
            "无法初始化本地 SQLite 数据库 (teamseatwatch.db)",
            &err.to_string(),
            &format!("请确认没有其他程序锁住数据库文件：{}", db_path.display()),
            suppress_open,
        ),
    };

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

    let open_addr = display_or_probe_addr(addr);
    let open_url = format!("http://{open_addr}");
    tracing::info!("哆啦A梦 · TSW 工作台已就绪: {open_url}");
    tracing::info!("本地数据目录: {}", data_dir.display());

    if addr.ip().is_loopback() || addr.ip().is_unspecified() {
        open_browser_url(&open_url, suppress_open);
    }

    if let Err(err) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        fatal_startup_error(
            "HTTP 服务运行异常退出",
            &err.to_string(),
            "可尝试重新启动工作台。",
            suppress_open,
        );
    }
}

/// 将 `0.0.0.0:PORT` 规范化为可探测/可访问的 `127.0.0.1:PORT`。
fn display_or_probe_addr(addr: SocketAddr) -> SocketAddr {
    if addr.ip().is_unspecified() {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), addr.port())
    } else {
        addr
    }
}

/// 探测目标本地端口是否已运行本工作台（直接走原始回环 TCP，免受系统代理/TUN 干扰）。
async fn probe_existing_workbench(addr: SocketAddr) -> bool {
    let probe = async {
        let mut stream = TcpStream::connect(addr).await.ok()?;
        let req = format!(
            "GET /api/v1/health HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            addr
        );
        stream.write_all(req.as_bytes()).await.ok()?;
        let mut buf = Vec::with_capacity(512);
        let mut tmp = [0u8; 512];
        while buf.len() < 2048 {
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let text = String::from_utf8_lossy(&buf);
        let ok_status = text.starts_with("HTTP/1.1 200") || text.starts_with("HTTP/1.0 200");
        let is_tsw = text.contains("\"service\":\"teamseatwatch\"")
            || (text.contains("\"status\":\"ok\"") && text.contains("\"version\":\"2."));
        Some(ok_status && is_tsw)
    };

    tokio::time::timeout(Duration::from_millis(1500), probe)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

fn open_browser_url(url: &str, suppress_open: bool) {
    if suppress_open {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
}

/// 遇到端口冲突或启动错误时打印清晰中文诊断，并在交互式终端下等待回车后再退出，防止双击黑框一闪而过。
fn fatal_startup_error(title: &str, detail: &str, suggestion: &str, suppress_pause: bool) -> ! {
    eprintln!("\n============================================================");
    eprintln!("[启动失败] {title}");
    eprintln!("详细原因: {detail}");
    eprintln!("解决建议:\n  {suggestion}");
    eprintln!("============================================================\n");

    if !suppress_pause && io::stdin().is_terminal() {
        eprintln!("请按回车键 (Enter) 关闭此窗口...");
        let mut line = String::new();
        let _ = io::stdin().read_line(&mut line);
    }
    std::process::exit(1);
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("收到退出信号，正在优雅关闭服务...");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn probe_existing_workbench_distinguishes_tsw_from_foreign_service() {
        // 1. 模拟已运行的本工作台健康接口
        let tsw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tsw_addr = tsw_listener.local_addr().unwrap();
        let tsw_task = tokio::spawn(async move {
            if let Ok((mut s, _)) = tsw_listener.accept().await {
                let mut req_buf = [0u8; 256];
                let _ = s.read(&mut req_buf).await;
                let body = r#"{"service":"teamseatwatch","status":"ok","version":"2.0.0"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        assert!(probe_existing_workbench(tsw_addr).await);
        let _ = tsw_task.await;

        // 2. 模拟占用同端口的其他无关服务
        let foreign_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let foreign_addr = foreign_listener.local_addr().unwrap();
        let foreign_task = tokio::spawn(async move {
            if let Ok((mut s, _)) = foreign_listener.accept().await {
                let mut req_buf = [0u8; 256];
                let _ = s.read(&mut req_buf).await;
                let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found";
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        assert!(!probe_existing_workbench(foreign_addr).await);
        let _ = foreign_task.await;
    }
}
