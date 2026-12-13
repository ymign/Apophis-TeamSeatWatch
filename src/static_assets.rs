use axum::{
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use rust_embed::Embed;

/// 将 React/TypeScript 编译后的静态产物直接内嵌进单可执行文件，彻底摆脱独立 Web 服务器与 Node 运行时依赖。
#[derive(Embed)]
#[folder = "web/dist/"]
struct FrontendAssets;

pub async fn serve_static(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let requested = if path.is_empty() { "index.html" } else { path };

    if let Some(file) = FrontendAssets::get(requested) {
        return asset_response(requested, file.data.into_owned());
    }

    // SPA 路由回退至 index.html
    if let Some(index) = FrontendAssets::get("index.html") {
        return asset_response("index.html", index.data.into_owned());
    }

    (StatusCode::NOT_FOUND, "Frontend assets not built").into_response()
}

fn asset_response(path: &str, bytes: Vec<u8>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, mime.as_ref())],
        bytes,
    )
        .into_response()
}
